//! The stub build's Forms maths, under the names the solidcore build re-exports from its adapter
//! (`solidcraft_kernel::form_services`). The stub has no kernel: a call that can refuse refuses
//! with [`NO_KERNEL`]; one that cannot answers a value no caller takes for a real one (false,
//! NaN), counted as unanswered. Its types are the plain data the feature builds or reads.
// The stub answers without reading the arguments.
#![allow(unused_variables)]

use std::fmt;

use super::NO_KERNEL;

/// A Forms call refused by the stub build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused(&'static str);

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {NO_KERNEL}", self.0)
    }
}

impl std::error::Error for Refused {}

/// A Forms answer, or the stub's refusal.
pub type Result<T> = std::result::Result<T, Refused>;

fn refused<T>(call: &'static str) -> Result<T> {
    Err(Refused(call))
}

fn nan() -> cad_values::Vec3 {
    cad_values::Vec3::new(f64::NAN, f64::NAN, f64::NAN)
}

/// Control cages: primitives, extrusion, projection, offsets and cubic tensor fits.
pub mod form_cage {
    use super::{Result, refused};
    use cad_values::Vec3;

    /// The most controls an editable cage may have (solidcore's bound).
    pub const MAX_POINTS: usize = 200_000;
    /// The most faces an editable cage may have (solidcore's bound).
    pub const MAX_FACES: usize = 200_000;

    /// A cage primitive's family.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Primitive {
        /// A rectangular solid.
        Box,
        /// An open rectangular grid.
        Plane,
        /// A spherified cube.
        Quadball,
        /// A cylinder with quad end caps.
        Cylinder,
        /// A latitude-longitude sphere with quad poles.
        Sphere,
        /// A periodic torus.
        Torus,
        /// A hollow, closed tube.
        Tube,
        /// A capped pipe on an open sampled path.
        Pipe,
    }

    /// Project onto a line or a plane.
    #[derive(Clone, Copy, Debug)]
    pub enum Projection {
        /// Project onto a line.
        Line,
        /// Project onto a plane.
        Plane,
    }

    /// What an extrusion moves: face slots onto the cap, or a strip on true free edges.
    #[derive(Clone, Copy, Debug)]
    pub enum ExtrusionSelection<'a> {
        /// Move these face slots onto the cap.
        Faces(&'a [usize]),
        /// Add a strip to these true free edges.
        Boundary(&'a [[usize; 2]]),
    }

    /// One side face an extrusion appended.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct ExtrusionWall {
        /// Face index in the result.
        pub face: usize,
        /// Directed edge on the source cage.
        pub base: [usize; 2],
        /// Directed edge on the cap.
        pub cap: [usize; 2],
    }

    /// Coordinates and oriented faces of a generated control cage.
    pub struct CageGeometry {
        /// The controls.
        pub points: Vec<Vec3>,
        /// The corners of each face.
        pub faces: Vec<Vec<usize>>,
    }

    /// An extruded cage, its cap controls and its walls.
    pub struct CageExtrusion {
        /// The cage.
        pub cage: CageGeometry,
        /// Old selected control to its translated cap control.
        pub cap: std::collections::BTreeMap<usize, usize>,
        /// The appended side faces.
        pub walls: Vec<ExtrusionWall>,
    }

    /// Refused: no kernel extrudes a cage.
    pub fn extrude(points: &[Vec3], faces: &[Vec<usize>], selection: ExtrusionSelection<'_>, delta: Vec3, influence: bool) -> Result<CageExtrusion> {
        refused("Form cage extrusion")
    }

    /// Refused: no kernel moves a control.
    pub fn displaced(point: Vec3, delta: Vec3) -> Result<Vec3> {
        refused("Form control move")
    }

    /// Refused: no kernel projects controls.
    pub fn project(points: &[Vec3], projection: Projection, direction: Option<Vec3>, origin: Option<Vec3>) -> Result<Vec<Vec3>> {
        refused("Form projection")
    }

    /// Refused: no kernel checks a primitive.
    pub fn validate(dimensions: [f64; 3], segments: [usize; 3], radii: [f64; 2], path: &[Vec3]) -> Result<()> {
        refused("Form primitive")
    }

    /// Refused: no kernel builds a primitive cage.
    pub fn build(kind: Primitive, dimensions: [f64; 3], segments: [usize; 3], radii: [f64; 2], path: &[Vec3]) -> Result<CageGeometry> {
        refused("Form primitive")
    }

    /// Refused: no kernel builds a radial box.
    pub fn radial_box(size: f64, spans: usize) -> Result<CageGeometry> {
        refused("Form radial box")
    }

    /// Refused: no kernel offsets controls.
    pub fn offset_controls(points: &[Vec3], faces: &[Vec<usize>], distance: f64) -> Result<Vec<Vec3>> {
        refused("Form control offset")
    }

    /// Refused: no kernel fits a cubic tensor.
    pub fn fit_cubic_tensor(
        samples: &[Vec3],
        parameters: &[f64],
        tangents: &[[Option<Vec3>; 2]; 4],
    ) -> Result<solidcore_nurbs::interpolation::Interpolated<3>> {
        refused("Form cubic tensor fit")
    }

    /// Refused: no kernel fits a start tangent.
    pub fn cubic_start_tangent(parameters: &[f64], points: &[Vec3]) -> Result<Vec3> {
        refused("Form start tangent")
    }

    /// Refused: no kernel builds a ruled strip.
    pub fn ruled_strip(seam: &[[f64; 4]], delta: Vec3) -> Result<Vec<[f64; 4]>> {
        refused("Form ruled strip")
    }
}

/// Catmull-Clark subdivision: stencils, limits, display normals and trim walls.
pub mod form_subdivision {
    use super::{Result, nan, refused};
    use crate::stub::unanswered;
    use cad_values::Vec3;

    /// One edge of a subdivision step.
    #[derive(Clone, Copy, Debug)]
    pub struct StepEdge {
        /// Canonical endpoint identities.
        pub vertices: [usize; 2],
        /// One or two adjacent face identities in encounter order.
        pub faces: [Option<usize>; 2],
        /// Authored edge sharpness before decay.
        pub sharpness: f64,
    }

    /// A trim wall's preview: its top, normals and the controls it moves.
    pub struct TrimWallGeometry {
        /// The wall's top stations.
        pub top: Vec<Vec3>,
        /// The normals along it.
        pub normals: Vec<Vec3>,
        /// The two controls it moves.
        pub controls: [Vec3; 2],
    }

    /// Refused: no kernel subdivides.
    pub fn step_points(points: &[Vec3], faces: &[Vec<usize>], edges: &[StepEdge], incident: &[Vec<usize>], corners: &[f64]) -> Result<Vec<Vec3>> {
        refused("Form subdivision")
    }

    /// Refused: no kernel makes display normals.
    pub fn vertex_normals(points: &[Vec3], triangles: &[[u32; 3]]) -> Result<Vec<Vec3>> {
        refused("Form display normals")
    }

    /// Refused: no kernel takes a centroid.
    pub fn centroid(points: impl ExactSizeIterator<Item = Vec3>) -> Result<Vec3> {
        refused("Form centroid")
    }

    /// Unanswered: false.
    pub fn extrusion_delta(delta: Vec3) -> bool {
        unanswered("form_services::extrusion_delta", false)
    }

    /// Unanswered: NaN.
    pub fn decay_sharpness(sharpness: f64) -> f64 {
        unanswered("form_services::decay_sharpness", f64::NAN)
    }

    /// Unanswered: a vector of NaN.
    pub fn crease_limit(point: Vec3, neighbors: [Vec3; 2]) -> Vec3 {
        unanswered("form_services::crease_limit", nan())
    }

    /// Unanswered: a vector of NaN.
    pub fn smooth_limit(point: Vec3, neighbors: impl IntoIterator<Item = Vec3>, diagonals: impl IntoIterator<Item = Vec3>, valence: usize) -> Vec3 {
        unanswered("form_services::smooth_limit", nan())
    }

    /// Unanswered: nothing.
    pub fn star_tangents(derivatives: &[Vec3]) -> Vec<Vec3> {
        unanswered("form_services::star_tangents", Vec::new())
    }

    /// Unanswered: false.
    pub fn converged_limit(current: Vec3, previous: Vec3) -> bool {
        unanswered("form_services::converged_limit", false)
    }

    /// Unanswered: a net of NaN.
    pub fn regular_bezier(net: [Vec3; 16]) -> [Vec3; 16] {
        unanswered("form_services::regular_bezier", [nan(); 16])
    }

    /// Refused: no kernel checks a trim wall.
    pub fn validate_trim_wall_delta(delta: Vec3) -> Result<()> {
        refused("Form trim wall")
    }

    /// Refused: no kernel moves a trim wall.
    pub fn move_trim_wall(delta: Vec3, offset: Vec3) -> Result<Vec3> {
        refused("Form trim wall")
    }

    /// Refused: no kernel builds a trim wall.
    pub fn trim_wall(base: &[Vec3], controls: [Vec3; 2], delta: Vec3) -> Result<TrimWallGeometry> {
        refused("Form trim wall")
    }
}

/// Match: continuation, stations and residuals.
pub mod form_match {
    use super::{Result, refused};
    use crate::stub::unanswered;
    use cad_values::Vec3;

    /// One boundary station of a Match.
    #[derive(Clone, Copy, Debug)]
    pub struct Station {
        /// Across-boundary direction in chart coordinates.
        pub across: [f64; 2],
        /// Whether the target has a tangent-plane condition here.
        pub differential: bool,
        /// Direction sign for the oriented target tangent.
        pub direction: f64,
        /// Whether this station fixes all three positional components.
        pub vertex: bool,
    }

    /// Mirrored displacement columns; the stub makes none.
    #[derive(Clone, Debug)]
    pub struct MirrorColumns(crate::stub::Never);

    impl MirrorColumns {
        /// Refused: no kernel pairs mirrored columns.
        pub fn new(partners: Vec<usize>, normal: Normal) -> Result<MirrorColumns> {
            refused("Match mirror columns")
        }
    }

    /// The mirror plane's normal as [`MirrorColumns::new`] takes it: the kernel's vector in the
    /// solidcore build, so callers convert with `.into()` in both builds.
    #[derive(Clone, Copy, Debug)]
    pub struct Normal(pub Vec3);

    impl From<Vec3> for Normal {
        fn from(v: Vec3) -> Normal {
            Normal(v)
        }
    }

    /// Evaluated source or support derivatives.
    #[derive(Clone, Copy, Debug)]
    pub struct Jet {
        /// Surface position.
        pub point: Vec3,
        /// First partial derivative along U.
        pub du: Vec3,
        /// First partial derivative along V.
        pub dv: Vec3,
        /// Second partial derivative along U.
        pub duu: Vec3,
        /// Mixed second partial derivative.
        pub duv: Vec3,
        /// Second partial derivative along V.
        pub dvv: Vec3,
    }

    /// Exact coordinates and the support differential at a target station.
    #[derive(Clone, Copy, Debug)]
    pub struct Target {
        /// Whether the station is a corner.
        pub corner: bool,
        /// Boundary position.
        pub point: Vec3,
        /// Boundary tangent before orientation.
        pub tangent: Vec3,
        /// Oriented support normal.
        pub normal: Vec3,
        /// Support surface derivatives.
        pub support: Jet,
    }

    /// Refused: no kernel continues control rows.
    pub fn quadratic_extension(point: Vec3, inward: Vec3, second: Vec3) -> Result<Vec3> {
        refused("Match continuation")
    }

    /// Unanswered: false.
    pub fn retain_station(point: Vec3, target: Vec3, position_tolerance: f64) -> bool {
        unanswered("form_services::retain_station", false)
    }

    /// The stub searches nothing: the target at the interval's start.
    pub fn closest<T, E>(
        point: Vec3,
        interval: [f64; 2],
        at: impl Fn(f64) -> std::result::Result<T, E>,
        position: impl Fn(&T) -> Vec3,
    ) -> std::result::Result<T, E> {
        unanswered("form_services::closest", at(interval[0]))
    }

    /// Refused: no kernel measures a Match residual.
    pub fn residual(jet: Jet, target: Target, order: usize, diagonal: f64) -> Result<[f64; 3]> {
        refused("Match residual")
    }

    /// Refused: no kernel solves a Match step.
    pub fn step(
        samples: impl ExactSizeIterator<Item = (Station, Target, Jet, Jet)>,
        response: &[Vec<[f64; 6]>],
        mirror: Option<&MirrorColumns>,
        order: usize,
        curvature_tolerance: f64,
        diagonal: f64,
    ) -> Result<Vec<Vec3>> {
        refused("Match step")
    }
}

/// The Form curve checks.
pub mod form_curves {
    use crate::stub::unanswered;
    use cad_values::Vec3;

    /// Unanswered: nothing.
    pub fn selection_normal(du: Vec3, dv: Vec3) -> Option<Vec3> {
        unanswered("form_services::selection_normal", None)
    }

    /// Unanswered: false.
    pub fn stations_agree(a: Vec3, b: Vec3, tolerance: f64) -> bool {
        unanswered("form_services::stations_agree", false)
    }
}

/// Symmetry: a cage mirrored about a plane.
pub mod form_symmetry {
    use cad_geom::symmetry::MirrorPlane;
    use cad_values::Vec3;

    /// Controls and the faces they span.
    #[derive(Clone, Copy, Debug)]
    pub struct Cage<'a> {
        /// The controls.
        pub points: &'a [Vec3],
        /// The corners of each face, as indices of `points`.
        pub faces: &'a [Vec<usize>],
    }

    /// Which half of a cage a mirror keeps.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum MirrorKeep {
        /// The side the plane's normal points to.
        Positive,
        /// The other side.
        Negative,
        /// Neither: both halves meet in the middle.
        Average,
    }

    /// The controls of a cage made symmetric.
    #[derive(Debug)]
    pub struct Symmetric {
        /// Where the controls go.
        pub points: Vec<Vec3>,
        /// The mirror image of each control.
        pub partners: Vec<usize>,
        /// The controls of the kept side.
        pub kept: Vec<bool>,
        /// What was done.
        pub report: Report,
    }

    /// What was done to the controls.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Report {
        /// Mirrored pairs.
        pub groups: usize,
        /// Controls that now lie on the plane.
        pub fixed: usize,
        /// Controls that moved by more than the tolerance.
        pub moved: usize,
        /// The largest move.
        pub largest_move: f64,
        /// Controls whose image missed their partner by more than the tolerance before.
        pub mismatched: usize,
        /// The largest miss.
        pub deviation: f64,
    }

    /// Why a cage was not made symmetric. The stub build has no kernel, so it always reports
    /// [`Unsymmetric::TooMuchWork`].
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Unsymmetric {
        /// No control lies on one side of the plane.
        PlaneMisses,
        /// The layout is not mirrored about the plane.
        NotMirrored,
        /// This many kept controls lie on the other side.
        Across(usize),
        /// The search reached its work limit.
        TooMuchWork,
    }

    /// Refused: no kernel mirrors a cage.
    pub fn mirrored(cage: Cage<'_>, plane: MirrorPlane, keep: MirrorKeep, tolerance: f64) -> Result<Symmetric, Unsymmetric> {
        Err(Unsymmetric::TooMuchWork)
    }
}
