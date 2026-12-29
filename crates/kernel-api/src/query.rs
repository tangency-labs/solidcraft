//! Exact queries of a body's record ([`Queries`]): points and tangents of its edges, where a point
//! lies on its faces and which way they face, how far a point is from an edge, the faces a ray
//! meets, the stretches of its edges on its outline. A record made ready for queries is the
//! kernel's own form ([`Queries::Query`]), held by the router; so is a face's exact surface
//! ([`Queries::FaceSurface`]), which finds the point of it nearest a given point.

use solidcraft_values::Vec3;

/// Where a point lies against a body ([`BodyQueries::classify_point`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointClass {
    /// In the body's material.
    Inside,
    /// Outside the material, or in a cavity.
    Outside,
    /// Within the body's tolerance of a face, an edge or a vertex.
    OnBoundary,
}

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
/// origin (the query `cylinder_axial_extent`).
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
    /// The area of the face it stands for (mm²); 0 for a point of the face's trims, read so
    /// that the edges and vertices are too.
    pub area: f64,
}

/// Points on every face of a body, each with the area it stands for (the router's
/// `Body::area_samples`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AreaSamples {
    /// The spacing the points were placed at (mm): the one asked for, or coarser, to keep to
    /// about as many points as asked for at most.
    pub spacing: f64,
    /// The points, face by face.
    pub points: Vec<AreaSample>,
    /// The faces that gave no point: the kernel could not open, cut or evaluate them.
    pub unsampled: Vec<usize>,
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
