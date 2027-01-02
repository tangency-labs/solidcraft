//! Faces about an axis and analytic surfaces carried on ([`SurfaceAxes`]): a face's section by a
//! plane through its axis, the axis faces share, how faces lie about an axis, points round one,
//! the levels where a line meets a surface carried on without end, whether two surfaces are one,
//! the faces beside a face and the draft of the walls round it.

use cad_geom::Aabb3;
use cad_values::{Plane, Vec2, Vec3};
use solidcore_record::brep::Surface;

use crate::Backend;
use crate::FaceExact;
use crate::face_surface::FaceSurface;

/// A piece of an axial section, in the plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AxialPiece {
    /// A segment of a line of a cylinder or a cone.
    Line {
        /// Where it starts.
        start: [f64; 3],
        /// Where it ends.
        end: [f64; 3],
    },
    /// An arc, counter-clockwise about the plane's normal from `start` to `end`.
    Arc {
        /// The circle's centre.
        centre: [f64; 3],
        /// Where it starts.
        start: [f64; 3],
        /// Where it ends.
        end: [f64; 3],
    },
    /// A whole circle.
    Circle {
        /// The circle's centre.
        centre: [f64; 3],
        /// Its radius.
        radius: f64,
    },
}

/// The axis a set of faces share, as [`SurfaceAxes::common_axis`] finds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CommonAxis {
    /// Every face is revolved about the line through `origin` along the unit `axis`; `by` is the
    /// face whose axis it is (an index into the faces passed).
    About {
        /// A point on the axis.
        origin: [f64; 3],
        /// The unit axis.
        axis: [f64; 3],
        /// The face that gave it.
        by: usize,
    },
    /// No face gives an axis: only planes and spheres.
    Undetermined,
    /// Face `face` is not revolved about the first axis tried, and no other face's axis holds
    /// every face.
    NotAbout {
        /// The face, as an index into the faces passed.
        face: usize,
    },
    /// Face `face` is no surface of revolution or plane.
    Unproved {
        /// The face, as an index into the faces passed.
        face: usize,
    },
}

/// How a set of points lies about an axis ([`SurfaceAxes::faces_about_axis`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisSpread {
    /// The least distance of a point from the axis.
    pub near: f64,
    /// The greatest.
    pub far: f64,
    /// The widest turn about the axis with no point in it (radians).
    pub gap: f64,
    /// The most a normal leans along the axis: the greatest `|n · axis|` of the unit normals.
    pub lean: f64,
}

/// Faces about an axis and analytic surfaces carried on, in one kernel
/// ([`crate::OpKind::Query`]).
pub trait SurfaceAxes: Backend {
    /// The body's outer radius at stations along `origin + t * direction`, laid into
    /// `plane`. B-rep bodies use trimmed sections and keep shoulders in their own
    /// two-point runs. Mesh bodies use their own facets. `None` asks the caller for
    /// the display-mesh outline of a tilted body beyond the exact section budget.
    fn spun_profile(
        &self,
        body: &Self::Form,
        origin: Vec3,
        direction: Vec3,
        plane: &Plane,
        intervals: u16,
    ) -> Result<Option<Vec<Vec<Vec2>>>, Self::Error>;

    /// The section of face `face` by `plane` when its surface is one of revolution the record
    /// holds and the plane holds its axis; `None` for any other face or plane, a plane face, a
    /// mesh body or an index out of range; empty when the plane misses the face.
    fn axial_face_section(&self, body: &Self::Form, face: usize, plane: &Plane) -> Result<Option<Vec<AxialPiece>>, Self::Error>;
    /// [`SurfaceAxes::axial_face_section`], and a plane face too when its normal lies in `plane`.
    fn revolved_face_section(&self, body: &Self::Form, face: usize, plane: &Plane) -> Result<Option<Vec<AxialPiece>>, Self::Error>;
    /// Gives the ends of `pieces`, the [`SurfaceAxes::revolved_face_section`]s of `body`'s faces
    /// by one plane, that lie within a few model tolerances of each other one shared point, in
    /// place. A mesh body moves nothing.
    fn weld_section_ends(&self, body: &Self::Form, pieces: &mut [AxialPiece]);
    /// The axis faces `faces` (each a body and a face of it) are all revolved about.
    fn common_axis(&self, faces: &[(&Self::Form, usize)]) -> Result<CommonAxis, Self::Error>;
    /// The axis `body` is a whole solid of revolution about (a point on it and its unit
    /// direction): every face turned about it or a plane square to it, and the shell closed.
    /// `None` for any other body, such as one turned only part of the way round or a sheet.
    fn revolution_axis(&self, body: &Self::Form) -> Result<Option<([f64; 3], [f64; 3])>, Self::Error>;
    /// How faces `faces` of `body` lie about the line through `on` along `dir`, sampled on their
    /// exact edges and surfaces.
    fn faces_about_axis(&self, body: &Self::Form, faces: &[usize], on: Vec3, dir: Vec3) -> Result<AxisSpread, Self::Error>;
    /// How far `body` goes round the line through `on` along `axis` from the side `towards` lies on:
    /// the greatest angle (radians, right-hand rule) at a vertex or where an exact edge or an exact
    /// face stops rising. A whole turn when a curved face, or an edge that is curved or beside one,
    /// crosses that side, or when an edge or a face can't be read; a flat face with straight edges
    /// across it counts by its corners.
    fn farthest_turn_about(&self, body: &Self::Form, on: Vec3, axis: Vec3, towards: Vec3) -> Result<f64, Self::Error>;
    /// `count` points `radius` from the line through `on` along `dir`, at `level` along it from
    /// `on`, evenly round it. `None` for a number that is not finite or a `dir` of no length.
    fn points_round_axis(&self, on: Vec3, dir: Vec3, level: f64, radius: f64, count: usize) -> Option<Vec<Vec3>>;
    /// The levels along `plane`'s normal where the line through each of `points` along it meets
    /// `surface` carried on without end (a torus: its bounding sphere's span).
    fn extended_levels(&self, surface: &FaceSurface, plane: &Plane, points: &[Vec3]) -> Vec<f64>;
    /// As [`SurfaceAxes::extended_levels`], a torus met by its tube.
    fn meeting_levels(&self, surface: &FaceSurface, plane: &Plane, points: &[Vec3]) -> Vec<f64>;
    /// [`SurfaceAxes::meeting_levels`] for the one line through `on` along `dir`, from `on`.
    fn meeting_levels_on_axis(&self, surface: &FaceSurface, on: Vec3, dir: Vec3) -> Option<Vec<f64>>;
    /// Whether `a` and `b` are one surface within `tol` inside `region`.
    fn same_surface(&self, a: &FaceSurface, b: &FaceSurface, tol: f64, region: &Aabb3) -> bool;
    /// Whether two faces' exact surfaces are one surface within `tol`.
    fn same_exact_surface(&self, a: &FaceExact, b: &FaceExact, tol: f64) -> bool;
    /// Whether the record surface `surface` is one of revolution about the line through `origin`
    /// along `axis`, within `tol` over `reach`.
    fn turns_about(&self, surface: &Surface, origin: Vec3, axis: Vec3, tol: f64, reach: f64) -> bool;
    /// The faces that share an edge with face `face`, each once, in face order.
    fn face_neighbours(&self, body: &Self::Form, face: usize) -> Vec<usize>;
    /// The draft the faces beside the planar face `face` follow it with: `Some(Some(angle))` when
    /// they all lean by one angle, `Some(None)` when they do not; `None` when `face` is no plane.
    fn walls_draft_to(&self, body: &Self::Form, face: usize) -> Option<Option<f64>>;
}
