//! Queries on one body in one kernel session ([`Probes::probe`]), general to any kernel: where a
//! ray meets the body's faces, a face's outward normal at a point, whether a point lies on a face,
//! and whether a point is in the body's material. A caller that asks many in a row (a scan of
//! rays, a search for a peak) asks them in one session, so the kernel takes the body once. With
//! them: the kernel's zone tolerance for a model of a given size, and a surface evaluated by its
//! parameters (its point and first derivatives, the parameters of a point, its B-spline net).

use solidcore_record::brep::Surface;

use crate::Backend;

/// Where a ray met a face of a probed body ([`BodyProbe::ray_hits`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProbeHit {
    /// The face, by its index in the body's record; `None` for a face the record does not name.
    pub face: Option<usize>,
    /// The point where the ray meets the face.
    pub point: [f64; 3],
    /// The distance from the ray's origin to the point, along the ray.
    pub distance: f64,
}

/// The control net of a B-spline surface as the kernel evaluates it ([`Probes::surface_net`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SplineNet {
    /// The degrees along u and v.
    pub degree: [usize; 2],
    /// The number of control points along u and v.
    pub count: [usize; 2],
    /// The knots along u and v.
    pub knots: [Vec<f64>; 2],
    /// The homogeneous control points `[wx, wy, wz, w]`, u fastest.
    pub ctrl: Vec<[f64; 4]>,
}

/// What [`BodyProbe::wall_scan`] is asked: points and lines in the plane of the probed body's
/// mating face.
#[derive(Clone, Debug, PartialEq)]
pub struct WallQuery {
    /// The mating face, by the record indices of its faces: one face, or coplanar faces of the
    /// body (an I-section's two flange toes); at least one, and the kernel caps their number.
    pub faces: Vec<usize>,
    /// A point on the face's plane: the plane's coordinates start there.
    pub origin: [f64; 3],
    /// Unit, in the face's plane.
    pub x: [f64; 3],
    /// Unit, in the face's plane; `z = x × y` points into the member.
    pub y: [f64; 3],
    /// The member's axis: the tube test runs in the plane square to it.
    pub section_axis: [f64; 3],
    /// How deep to look past the face, mm (the kernel caps it).
    pub reach: f64,
    /// How far in front of the plane material counts as proud, mm (the kernel caps it).
    pub front: f64,
    /// The plane points to judge (hole centres and rims, the plate's region); the kernel caps
    /// their number.
    pub points: Vec<[f64; 2]>,
    /// The scan segments, from their first point to their second; the kernel caps their number.
    pub lines: Vec<([f64; 2], [f64; 2])>,
}

/// What a ray along `z` through one point of a [`WallQuery`]'s plane meets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallVerdict {
    /// It enters by the face and passes one wall (or, for a tube, a wall, the enclosed hollow
    /// and one more wall), whose far faces are parallel to the plane within a 14% slope.
    Flat,
    /// It enters by a concave curved face: a root radius (material outside its circle).
    RootRadius,
    /// It enters by a convex curved face: a corner radius.
    CornerRadius,
    /// It enters by the face, but the material goes on past the wall's back face (a web, a
    /// stiffener), or ends on a face that is not parallel to the plane within a 14% slope.
    Behind,
    /// It misses the face, outside its outer boundary.
    Off,
    /// It misses the face inside its outer boundary: one of its holes.
    Open,
    /// Material stands in front of the plane, within `front`.
    Proud,
}

/// Where a scan line's verdict starts ([`WallScan::lines`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallRun {
    /// Where the run starts along its line, 0 at the line's first point and 1 at its second.
    pub from: f64,
    /// The verdict from there to the next run.
    pub verdict: WallVerdict,
}

/// What [`BodyProbe::wall_scan`] found.
#[derive(Clone, Debug, PartialEq)]
pub struct WallScan {
    /// The first wall's thickness at the plane's origin: the distance along `z` from the plane
    /// to the nearest back face there (a taper's, measured at the origin). 0 when the face has no
    /// back face.
    pub thickness: f64,
    /// A second wall across an enclosed hollow: the member is a tube.
    pub tube: bool,
    /// The back face nearest the origin slopes (up to 14%): taper washers.
    pub taper: bool,
    /// One verdict per query point.
    pub points: Vec<WallVerdict>,
    /// Per query point, how deep a [`WallVerdict::Flat`] ray leaves the member (the first
    /// wall's back face, or for a tube the far wall's outside), mm from the plane; 0 for any
    /// other verdict.
    pub exits: Vec<f64>,
    /// One list per query line, its runs in order along it.
    pub lines: Vec<Vec<WallRun>>,
}

/// One body in one kernel session ([`Probes::probe`]). Faces are named by their index in the
/// body's record.
pub trait BodyProbe {
    /// The body's zone tolerance (mm): how far apart two of its points may be and still be one.
    fn zone_tolerance(&mut self) -> f64;
    /// Where the ray from `origin` along `direction` meets the body's faces. `None` for a ray the
    /// kernel refuses (not finite, no direction) or a query that fails.
    fn ray_hits(&mut self, origin: [f64; 3], direction: [f64; 3]) -> Option<Vec<ProbeHit>>;
    /// The normal of face `face` at `p`, out of the material, `p` taken onto the face within the
    /// face's band of the body's tolerance; not scaled to length one. `None` for a point not on
    /// the face, a face with material on both sides, or a query that fails.
    fn outward_normal(&mut self, face: usize, p: [f64; 3]) -> Option<[f64; 3]>;
    /// Whether `p` lies on face `face` itself (its trimmed area, an edge or a vertex of it)
    /// within `tolerance`.
    fn lies_on_face(&mut self, face: usize, p: [f64; 3], tolerance: f64) -> bool;
    /// The body's point classifier; while it lives, the probe asks nothing else.
    fn classifier(&mut self) -> Box<dyn PointMaterial + '_>;
    /// Whether a plate can sit flat on the faces `q.faces`, and what a bolt hole square to them
    /// would pass through, at each of `q`'s points and along each of its lines. `None` for a query
    /// the kernel refuses (a number not finite, no faces or a face the body does not have, `x` and `y` along one
    /// line, a reach, front or count past the kernel's caps) or a ray it cannot cast.
    fn wall_scan(&mut self, q: &WallQuery) -> Option<WallScan>;
}

/// The point classifier of a probed body ([`BodyProbe::classifier`]).
pub trait PointMaterial {
    /// Whether `p` lies in the body's material (`Some(true)`) or outside it or in a void
    /// (`Some(false)`), classified within `tolerance`; `None` for a point on the body's boundary
    /// or a classification that fails.
    fn material_at(&mut self, p: [f64; 3], tolerance: f64) -> Option<bool>;
}

/// A kernel's body probes, tolerances and surface evaluation.
pub trait Probes: Backend {
    /// A surface made ready for evaluation, the kernel's own.
    type SurfaceEval;

    /// The kernel's zone tolerance (mm) for a model whose size is about `size` (mm).
    fn zone_tolerance_for_size(&self, size: f64) -> f64;

    /// `f` with `body` in one kernel session; `call` names the session in reports.
    ///
    /// # Errors
    /// The kernel's refusal of a body it cannot take (a mesh body, one it holds no exact form of).
    fn probe<T>(&self, body: &Self::Form, call: &'static str, f: impl FnOnce(&mut dyn BodyProbe) -> T) -> Result<T, Self::Error>;

    /// `surface` made ready for evaluation; `None` for one the kernel cannot evaluate.
    fn surface_eval(&self, surface: &Surface) -> Option<Self::SurfaceEval>;
    /// The point and its first derivatives along u and v at `(u, v)`.
    fn surface_derivs(&self, surface: &Self::SurfaceEval, u: f64, v: f64) -> Option<([f64; 3], [f64; 3], [f64; 3])>;
    /// The parameters of the point of the surface nearest `p`, accepted within `accept` (mm).
    fn surface_project(&self, surface: &Self::SurfaceEval, p: [f64; 3], accept: f64) -> Option<[f64; 2]>;
    /// The surface's control net when it evaluates as a B-spline, else `None`.
    fn surface_net(&self, surface: &Self::SurfaceEval) -> Option<SplineNet>;
}
