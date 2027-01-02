//! Exact queries of a body's record ([`Queries`]): points and tangents of its edges, where a point
//! lies on its faces and which way they face, how far a point is from an edge, the faces a ray
//! meets, the stretches of its edges on its outline. A record made ready for queries is the
//! kernel's own form ([`Queries::Query`]), held by the router; so is a face's exact surface
//! ([`Queries::FaceSurface`]), which finds the point of it nearest a given point.

use cad_values::Vec3;
use solidcore_record::brep::{Brep, Surface};

use crate::body_values::PointClass;
use crate::{Backend, KernelError};

/// One stretch of an edge on a body's outline ([`Queries::query_outline_stretches`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutlineStretch {
    /// Into the record's edges.
    pub edge: usize,
    /// Its interval on the edge's parameter.
    pub range: [f64; 2],
    /// Its points at the ends of `range`.
    pub ends: [Vec3; 2],
    /// It is the whole edge.
    pub whole: bool,
}

/// The axial extent of a cylinder face's boundary along its axis, measured from its frame's
/// origin ([`Queries::query_cylinder_axial_extent`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxialExtent {
    /// Minimum and maximum projection along the cylinder's unit axis from its frame's origin
    /// (`[lo, hi]` with `lo < hi`).
    pub range: [f64; 2],
    /// Whether every boundary edge's axial extent met the requested tolerance (not capped by a
    /// subdivision budget).
    pub within_tolerance: bool,
}

/// The point of a face's surface nearest a given point ([`Queries::face_surface_closest`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfacePoint {
    /// Its (u, v), the face's.
    pub uv: [f64; 2],
    /// The point.
    pub point: [f64; 3],
    /// Its distance from the given point.
    pub distance: f64,
}

/// Position, outward unit normal, and area scale of a B-rep face at one parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceSurfaceSample {
    /// Point in model coordinates, in mm.
    pub point: [f64; 3],
    /// Unit normal in the sense of the face's outward use.
    pub normal: [f64; 3],
    /// Area element in mm² per unit of parameter area.
    pub jacobian: f64,
}

/// A face available for measurement on its surface and trims.
pub trait TrimmedFace {
    /// The parameter ranges, in order `[[u_min, u_max], [v_min, v_max]]`.
    fn uv_bounds(&self) -> [[f64; 2]; 2];

    /// The interior spans of the v line at `u`. An empty list is a valid line with no interior.
    /// `None` means the kernel could not determine the spans.
    fn v_spans(&mut self, u: f64) -> Option<Vec<[f64; 2]>>;

    /// Evaluate the surface within its parameter box. Use the spans or trim samples to select
    /// points on the trimmed face. `None` means the kernel could not evaluate the sample.
    fn sample(&self, uv: [f64; 2]) -> Option<FaceSurfaceSample>;

    /// Points on the trim curves in UV, including their endpoints. The samples help locate
    /// extrema but do not enclose them.
    fn boundary_samples(&mut self, samples_per_curve: u16) -> Option<Vec<[f64; 2]>>;
}

/// A point of a face with the area of the face it stands for (the router's
/// `Body::area_samples`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AreaSample {
    /// The face, by its index in the body's faces.
    pub face: usize,
    /// The point, on the face's own surface inside its trims, in model coordinates (mm).
    pub point: [f64; 3],
    /// The area of the face it stands for (mm²), by the midpoint rule: a face's areas add up to
    /// an estimate of its area, some percent off on a narrow face, not to its exact area. 0 for a
    /// point of the face's trims, read so that the edges and vertices are too.
    pub area: f64,
}

/// Points on every face of a body, each with the area it stands for (the router's
/// `Body::area_samples`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AreaSamples {
    /// The spacing the points were placed at (mm): the one asked for, or coarser, to keep to
    /// about as many points with an area as asked for at most (the points of the trims come on
    /// top).
    pub spacing: f64,
    /// The points, a part's face by face.
    pub points: Vec<AreaSample>,
    /// The faces that gave no point: the kernel could not open, cut or evaluate them.
    pub unsampled: Vec<usize>,
    /// Where the next part starts ([`AreaPart::from`]); `None` after the last one.
    pub next: Option<AreaPlace>,
}

/// A place among the points of the router's `Body::area_samples`: a strip of a face, both by the
/// kernel's own count, to hand back as it came ([`AreaPart::from`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AreaPlace {
    /// The face.
    pub face: usize,
    /// The strip of the face.
    pub strip: u32,
}

/// The part of a body's points the router's `Body::area_samples` gives in one call, so that a
/// caller need not hold millions of them at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AreaPart {
    /// Where it starts: at the start, or at the last part's [`AreaSamples::next`].
    pub from: AreaPlace,
    /// It ends soon after this many points (at least one).
    pub about: usize,
}

impl AreaPart {
    /// All the points in one part.
    pub const ALL: AreaPart = AreaPart { from: AreaPlace { face: 0, strip: 0 }, about: usize::MAX };
}

/// Where a ray meets a face of a body (the router's `Body::face_hits_by_ray`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceHit {
    /// The record face.
    pub face: usize,
    /// The point on the ray where it meets the face.
    pub point: [f64; 3],
    /// The distance from the ray's origin to the point, along the ray.
    pub distance: f64,
    /// Whether the ray goes into the material there (`true`) or out of it: told only for a clear
    /// crossing inside the face. `None` where the kernel doesn't tell it.
    pub enters: Option<bool>,
}

/// One body asked many questions in a row, where each may depend on the last answer: where rays
/// meet its faces and where points lie (the router's `Body::queries`). Each answer is the one the
/// body's own call gives; a kernel keeps what a question sets up for the next. A question that
/// fails leaves the others as they were.
pub trait BodyQueries {
    /// Every point where the ray from `origin` along `direction` meets a face, nearest first.
    ///
    /// # Errors
    /// Those of the router's `Body::face_hits_by_ray`.
    fn face_hits_by_ray(&mut self, origin: [f64; 3], direction: [f64; 3]) -> Result<Vec<FaceHit>, KernelError>;

    /// Where `point` lies against the body.
    ///
    /// # Errors
    /// Those of the router's `Body::classify_point`.
    fn classify_point(&mut self, point: Vec3) -> Result<PointClass, KernelError>;
}

/// What a wall between two faces may be (the router's `Body::offset_walls`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallLimits {
    /// The thinnest wall (mm).
    pub min_thickness: f64,
    /// The thickest wall (mm).
    pub max_thickness: f64,
    /// The largest angle between the two faces' normals, from straight apart (degrees).
    pub max_draft_degrees: f64,
    /// How far apart two points may be and be one (mm).
    pub slack: f64,
    /// How far a mid-surface may lie from the true one (mm), or with `tolerance_share` the most it
    /// may: an offset wall is proved within twice its tolerance, so its halfway offset is within it.
    pub tolerance: f64,
    /// A wall's tolerance as a share of its thickness, at most `tolerance`; 0 for `tolerance` itself.
    pub tolerance_share: f64,
}

/// How one face of a wall read against the other ([`OffsetWall::sides`]).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct WallSide {
    /// Grid points inside the face.
    pub interior: usize,
    /// Of them, those whose ball touched the other face square, within the limits.
    pub met: usize,
    /// Of them, those whose ball found no face across within reach.
    pub missed: usize,
    /// Of them, those whose ball touched the other face's surface outside the face.
    pub off: usize,
    /// Of them, those whose two normals lean further apart than the largest draft.
    pub steep: usize,
    /// Of them, those where the wall is thinner than the least thickness.
    pub too_thin: usize,
    /// Of them, those where the wall is thicker than the largest thickness.
    pub too_thick: usize,
    /// Points along the face's edges read.
    pub edges: usize,
    /// Of them, those whose ball touched the other face (or its surface within one wall past its
    /// edge).
    pub edges_met: usize,
    /// The largest angle between the two normals over the points read, from straight apart
    /// (degrees).
    pub draft_degrees: f64,
}

impl WallSide {
    /// Whether every point read met the other face.
    #[must_use]
    pub const fn whole(&self) -> bool {
        self.interior > 0 && self.met == self.interior && self.edges_met == self.edges
    }
}

impl OffsetWall {
    /// Whether the two faces met everywhere they were read, have as many holes, and nothing lies
    /// between them.
    #[must_use]
    pub fn whole(&self) -> bool {
        let [a, b] = &self.sides;
        let [ha, hb] = self.holes;
        a.whole() && b.whole() && ha == hb && self.blocked.is_none()
    }
}

/// Whether one face of a wall is the other's offset ([`OffsetWall::relation`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WallRelation {
    /// By closed form or by definition: the wall is `thickness ± bound` thick everywhere, `bound`
    /// the faces' own certified bounds (0 for analytic faces).
    Exact {
        /// The wall's thickness.
        thickness: f64,
        /// The certified bound on how far it departs from that.
        bound: f64,
    },
    /// Proved: the wall is `thickness ± bound` thick everywhere.
    Certified {
        /// The thickness the proof is about.
        thickness: f64,
        /// The proved bound.
        bound: f64,
    },
    /// Not shown to be an offset wall within the tolerance.
    Unproved,
}

/// What the kernel read between two faces of a body (the router's `Body::offset_walls`): the
/// balls that touch both faces at a grid of points of each, and whether one face is the other's
/// offset.
#[derive(Clone, Debug, PartialEq)]
pub struct OffsetWall {
    /// The two record faces, the lower first.
    pub faces: [usize; 2],
    /// The first face read against the second, and the second against the first.
    pub sides: [WallSide; 2],
    /// The mean, least and greatest thickness at points that met.
    pub thickness: Option<[f64; 3]>,
    /// How far the first face across was from the first face, met or not.
    pub nearest: Option<f64>,
    /// A record face between the two, and where.
    pub blocked: Option<(usize, [f64; 3])>,
    /// Of the balls checked for a blockage, those not proved clear of the other face (their contact
    /// may not be its nearest point).
    pub unproved_balls: usize,
    /// A point inside each face that met the other.
    pub inside: [Option<[f64; 3]>; 2],
    /// The holes (inner loops) of each face.
    pub holes: [usize; 2],
    /// The wall's thickness at points of its mid-surface: a point and the thickness there.
    pub field: Vec<([f64; 3], f64)>,
    /// The wall's tolerance (mm): its relation was proved within twice this.
    pub tolerance: f64,
    /// Whether it is an offset wall.
    pub relation: WallRelation,
    /// The kernel's refusal of the pair, in its words: then nothing else was read.
    pub refused: Option<String>,
}

/// The tip of a pointed hole of a body, and the wall behind it along the hole's axis (the router's
/// `Body::tip_walls`). The material may be thinner in another direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TipWall {
    /// The record face of the hole's cone; of a cone held in several faces, the first of them.
    pub face: usize,
    /// The tip.
    pub tip: [f64; 3],
    /// The first boundary of the body behind the tip. `None` where the kernel could not establish
    /// it.
    pub behind: Option<BehindTip>,
}

/// The boundary behind a hole's tip ([`TipWall::behind`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BehindTip {
    /// The record face met.
    pub face: usize,
    /// Where the hole's axis meets it.
    pub point: [f64; 3],
    /// The middle of the wall.
    pub middle: [f64; 3],
    /// The material between the tip and `point` (mm).
    pub thickness: f64,
}

/// The closest points of a curve or point and a body's chosen faces and edges, by the kernel's
/// minimum-distance solve on the exact geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MembersClosest {
    /// The solve's distance between the two points (a solve's, not certified).
    pub distance: f64,
    /// On the curve or point.
    pub from: [f64; 3],
    /// On the faces or edges.
    pub to: [f64; 3],
}

/// A face of a body of several solids, against the faces of its other solids, on the exact geometry:
/// two solids of one body that touch have faces that lie on each other, where a point names either.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TouchingFace {
    /// A point inside the face where no face of another solid lies. `None` where one lies at every
    /// point tried.
    pub free: Option<[f64; 3]>,
    /// A point inside the face: `free`, or else one where another solid's face lies.
    pub point: Option<[f64; 3]>,
    /// Whether a face of another solid lies on part of it or all of it.
    pub touched: bool,
}

/// A query the kernel refuses, in its words: a view not a finite unit vector, a size not
/// finite and positive, an edge or face it cannot read.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct QueryRefused(pub String);

/// The exact record queries of one kernel ([`crate::OpKind::Query`]).
pub trait Queries: Backend {
    /// A record made ready for exact queries, in the kernel's own form.
    type Query<'a>
    where
        Self: 'a;
    /// `record` made ready. A curve or surface the kernel cannot read is one the queries cannot
    /// evaluate, as a malformed one.
    fn query<'a>(&self, record: &'a Brep) -> Self::Query<'a>;
    /// `body` made ready: the record of the form this kernel holds the body in. A body another
    /// kernel holds has its record made, and that read counted where this is asked from.
    #[track_caller]
    fn query_of<'a>(&self, body: &'a Self::Form) -> Self::Query<'a>;
    /// The record `query` reads.
    fn query_record<'a>(&self, query: &Self::Query<'a>) -> &'a Brep
    where
        Self: 'a;

    /// Edge `e`'s point and derivative at `t` on its parameter. `None` for a traced intersection
    /// curve (its tangent is not held).
    fn query_edge_at(&self, query: &Self::Query<'_>, e: usize, t: f64) -> Option<(Vec3, Vec3)>;
    /// Edge `e`'s interval on its parameter, from its start vertex to its end vertex.
    fn query_edge_interval(&self, query: &Self::Query<'_>, e: usize) -> Option<[f64; 2]>;
    /// The faces edge `e` bounds, once for each time a loop uses it.
    fn query_edge_faces(&self, query: &Self::Query<'_>, e: usize) -> Vec<usize>;
    /// Points of edge `e` from its start to its end, each with its parameter, as many as keep the
    /// curve within `sag` mm of the chords between them (a sample, not a bound).
    fn query_edge_points(&self, query: &Self::Query<'_>, e: usize, sag: f64) -> Option<Vec<(f64, Vec3)>>;
    /// The stretches of the body's edges on its outline seen along `view` (a unit vector toward the
    /// viewer), for a body of size `size` (mm), edge by edge.
    fn query_outline_stretches(&self, query: &Self::Query<'_>, view: Vec3, size: f64) -> Result<Vec<OutlineStretch>, QueryRefused>;
    /// How far `p` is from edge `e`.
    fn query_edge_distance(&self, query: &Self::Query<'_>, e: usize, p: Vec3, sag: f64) -> Option<f64>;
    /// As [`Queries::query_edge_distance`], from `points`, the edge's own
    /// [`Queries::query_edge_points`] taken once by a caller measuring many points from one edge.
    fn query_edge_distance_from(&self, query: &Self::Query<'_>, e: usize, points: &[(f64, Vec3)], p: Vec3) -> Option<f64>;
    /// The parameters on face `f` of `p`, a point within `accept` mm of its surface.
    fn query_face_uv(&self, query: &Self::Query<'_>, f: usize, p: Vec3, accept: f64) -> Option<[f64; 2]>;
    /// Face `f`'s unit normal at its parameters `uv`, out of the material.
    fn query_face_normal(&self, query: &Self::Query<'_>, f: usize, uv: [f64; 2]) -> Option<Vec3>;
    /// Exact point on face `f`'s parameter surface at `uv`.
    fn query_face_point(&self, query: &Self::Query<'_>, f: usize, uv: [f64; 2]) -> Option<Vec3>;
    /// Whether `p` lies on face `f`: within `accept` mm of its surface, and inside its loops or
    /// within `accept` mm of one of them.
    fn query_face_contains(&self, query: &Self::Query<'_>, f: usize, p: Vec3, accept: f64) -> bool;
    /// The faces `p` lies on, nearest first, each with how far `p` is from it.
    fn query_faces_at(&self, query: &Self::Query<'_>, p: Vec3, accept: f64) -> Vec<(f64, usize)>;
    /// The faces that face against the curves `samples` lie on, ascending: each sample a point on a
    /// curve and its direction there, a face through it meant to face along that direction crossed
    /// with `normal`.
    fn query_faces_against(&self, query: &Self::Query<'_>, normal: Vec3, samples: &[(Vec3, Vec3)], accept: f64) -> Vec<usize>;
    /// Where the ray from `o` along `d` meets the faces ahead of `o`, no further than `reach`
    /// (`f64::INFINITY` for the whole ray): each meeting's distance, face and point, nearest first;
    /// the first face it cannot meet exactly (a torus, a spline, a revolution or a blend) and may
    /// reach as the error.
    fn query_ray(&self, query: &Self::Query<'_>, o: Vec3, d: Vec3, accept: f64, reach: f64) -> Result<Vec<(f64, usize, Vec3)>, usize>;
    /// As `query_ray`, but answering what it can: the meetings with every face the ray meets
    /// exactly, nearest first, and the first face it could not test (and may reach), if any. A
    /// meeting given is certain; the untested face could come before it.
    fn query_ray_known(&self, query: &Self::Query<'_>, o: Vec3, d: Vec3, accept: f64, reach: f64) -> (Vec<(f64, usize, Vec3)>, Option<usize>);
    /// Partial wall-segment answer; backends without certified enclosures retain uncertainty.
    fn query_ray_known_in_segment(
        &self,
        query: &Self::Query<'_>,
        o: Vec3,
        d: Vec3,
        accept: f64,
        reach: f64,
    ) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        self.query_ray_known(query, o, d, accept, reach)
    }
    /// Nearest point on the body's analytic faces strictly inside the ball about `center` of
    /// radius `radius`, and the untested non-analytic faces whose enclosing boxes may enter it.
    fn query_closest_in_ball_known(
        &self,
        query: &Self::Query<'_>,
        center: Vec3,
        radius: f64,
        accept: f64,
    ) -> (Option<(f64, usize, Vec3)>, Vec<usize>);
    /// Whether manifold edge `edge` meets its two adjacent faces outward (`Some(true)`, convex) or
    /// inward (`Some(false)`, concave) by more than `min_angle_rad` radians; `None` when it cannot
    /// be classified.
    fn query_sharp_edge_side(&self, query: &Self::Query<'_>, edge: usize, min_angle_rad: f64, accept: f64) -> Option<bool>;
    /// Parameter spans `[t_lo, t_hi]` along manifold edges whose adjacent faces meet convexly by
    /// more than `min_angle_rad` radians.
    fn query_sharp_convex_edges(&self, query: &Self::Query<'_>, min_angle_rad: f64, accept: f64) -> Vec<(usize, [f64; 2])>;
    /// Whether `p` lies within `margin` mm of any edge span `(edge, [t_lo, t_hi])` in `edges`.
    fn query_point_near_edges(&self, query: &Self::Query<'_>, edges: &[(usize, [f64; 2])], p: Vec3, margin: f64) -> bool;
    /// Conformingly subdivide coarse planar or straight-ruling triangles of `source` (decided from
    /// `record`'s exact face surfaces) for analysis sampling so planar faces gain interior vertices
    /// while keeping `0..source.positions.len()` untouched.
    fn subdivide_flat_edges(&self, source: &cad_mesh::Mesh, record: &Brep, max_edge: f64, max_verts: usize) -> Option<cad_mesh::Mesh>;

    /// Whether cylinder face `f`'s parameterisation puts the angle round its axis in `v` and its
    /// axial coordinate in `u`. `None` when `f` is out of range, not a cylinder, or cannot be
    /// read.
    fn query_cylinder_angle_in_v(&self, query: &Self::Query<'_>, f: usize) -> Option<bool>;

    /// The axial extent of cylinder face `f`'s boundary edges along its axis from its frame's
    /// origin, computed to within `tolerance` mm, together with whether every edge met
    /// `tolerance`. `None` when `f` is out of range, not a cylinder, `tolerance` is not finite
    /// and positive, an edge cannot be evaluated, or the boundary has no axial height.
    fn query_cylinder_axial_extent(&self, query: &Self::Query<'_>, f: usize, tolerance: f64) -> Option<AxialExtent>;

    /// Whether face `face`'s NURBS form turns its natural normal against its surface's: a
    /// shell's `forward` is about the face's surface, so the side the form is used on is
    /// `forward != turns`. `Some(false)` for a face without a form or whose form is its
    /// geometry (a blend, a sweep); `None` where the form does not evaluate.
    fn face_form_turns(&self, face: &solidcore_record::brep::Face) -> Option<bool>;

    /// A body face's exact surface, in the kernel's own form.
    type FaceSurface: std::fmt::Debug;
    /// Face `face` of `record`'s exact surface.
    fn face_surface(&self, record: &Brep, face: usize) -> Result<Self::FaceSurface, QueryRefused>;
    /// The face's parameter box, `[[u0, u1], [v0, v1]]`, in its own (u, v).
    fn face_surface_domain(&self, surface: &Self::FaceSurface) -> [[f64; 2]; 2];
    /// The point of the face's surface nearest `p`, from the guess `guess` (the face's (u, v)),
    /// within the face's parameter box.
    fn face_surface_closest(&self, surface: &Self::FaceSurface, p: [f64; 3], guess: [f64; 2]) -> Result<SurfacePoint, QueryRefused>;
    /// The point of the record surface `surface` at the parameters `uv`, exactly (the surface's
    /// own closed form or its basis functions, weights divided out). `None` where it has none
    /// there (`uv` not finite or outside a closed form's range). Refused where the kernel cannot
    /// evaluate the record.
    fn surface_at(&self, surface: &Surface, uv: [f64; 2]) -> Result<Option<Vec3>, QueryRefused>;
}
