//! A body held in its own kernel's form ([`HeldBody`]), the record made from it only when
//! something asks for the record.
//!
//! A kernel's result can stay in that kernel: the router keeps it behind the body handle, and
//! the record (`solidcore_record::brep::Brep`) is made from it ([`HeldBody::export`]) the first
//! time a caller reads the record. Every such read is counted by the router, by where it was
//! asked from, so a measurement shows which callers still need the record of a body that
//! another kernel holds.
//!
//! What a viewport needs of a body, the kernel answers itself on its own form: its box, its
//! triangles ([`HeldBody::tessellate`]), the faces a ray meets and which side of the body a
//! point is ([`HeldBody::ray`], [`HeldBody::classify`]). Each answer is optional: a kernel
//! that gives `None` has the router read the record and answer as for a solidcore body. A
//! kernel that gives its topology names faces by its own ids in the rays and points it answers,
//! and the router numbers them into the record's order; the triangles' faces and edges are
//! numbered as in the record the body exports, so a pick names the face the record has, should
//! the record be made later (to store the pick, say).

use serde::{Deserialize, Serialize};
use solidcore_record::brep::history::{EdgeOrigin, FaceProv};
use solidcore_record::brep::{Curve, Surface};

use crate::body_values::{Penetration, UseCurveInfo};
use crate::{BackendError, BackendId, ClassifiedPoint, Exported, FaceHit};

/// A held body's triangles ([`HeldBody::tessellate`]): what a viewport draws and picks. A
/// kernel that gives its topology ([`HeldBody::topology`]) names faces by its own ids and gives
/// each edge polyline's id ([`HeldMesh::edge_ids`]), and the router numbers them into the
/// record's order; one that gives no topology numbers faces and lists edges as the record it
/// exports does.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeldMesh {
    /// Vertex positions.
    pub positions: Vec<[f64; 3]>,
    /// Vertex normals, one per position (unit, pointing out of the material).
    pub normals: Vec<[f64; 3]>,
    /// Triangles as vertex index triples, counter-clockwise seen from outside.
    pub triangles: Vec<[u32; 3]>,
    /// The face each triangle lies on.
    pub tri_face: Vec<u64>,
    /// Each edge as a polyline.
    pub edges: Vec<Vec<[f64; 3]>>,
    /// Per edge, the faces it bounds (one or two).
    pub edge_faces: Vec<Vec<u64>>,
    /// Per edge, its id in the kernel's topology, for a kernel that gives one (every edge of
    /// the body, each once, in any order). Empty: the edges are in the record's order.
    pub edge_ids: Vec<u64>,
    /// Per edge: a seam between two pieces of one smooth surface, not drawn. Empty: none is.
    pub seams: Vec<bool>,
    /// Per edge: a tangent join between two faces, drawn as a smooth edge. Empty: none is.
    pub smooth: Vec<bool>,
    /// Per edge: a crease kept sharp however the faces beside it turn. Empty: none is.
    pub sharp: Vec<bool>,
}

/// A held body's topology in its kernel's own ids ([`HeldBody::topology`]): which faces, edges
/// and vertices it has and how they bound each other, with no geometry. The router numbers it
/// into the record's canonical order (`docs/native-brep.md`, "Canonical order") by walking it,
/// so a kernel's ids and the order of these lists never reach a name.
///
/// No edge of a solid is used more than twice. A kernel that keeps one edge where more faces meet
/// lists it as several, each with an id of its own:
///
/// 1. Where two solids touch along an edge, each has its own copy of the edge and of its end
///    vertices, also when the kernel keeps both in one shell.
/// 2. Where one solid touches itself along an edge, the faces are paired across the material: each
///    wedge has an edge of its own. If a face would then lie on two of these edges, the faces are
///    paired across the empty space instead, as long as that avoids it. The end vertices stay
///    shared.
/// 3. In a sheet, the first two uses keep the edge, and every further one has a boundary edge of
///    its own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeldTopology {
    /// The regions, the infinite region first.
    pub regions: Vec<HeldRegion>,
    /// Every face, in any order.
    pub faces: Vec<HeldFace>,
    /// Every edge, in any order.
    pub edges: Vec<HeldEdge>,
}

/// A region of a held body: its shells, and whether it is a void.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeldRegion {
    pub shells: Vec<HeldShell>,
    pub void: bool,
}

/// A shell of a held body, in its kernel's ids.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeldShell {
    /// Faces, each with whether the shell uses it forward, and the loose edges it holds.
    Faces { faces: Vec<(u64, bool)>, wires: Vec<u64> },
    /// Edges alone.
    Wire { edges: Vec<u64> },
    /// One vertex alone.
    Vertex { vertex: u64 },
}

/// A face of a held body: its id and its loops, in the kernel's stored order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldFace {
    pub id: u64,
    pub loops: Vec<HeldLoop>,
}

/// A loop of a held face.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeldLoop {
    /// Edges in order round the loop, each with whether the loop runs along it.
    Edges(Vec<(u64, bool)>),
    /// One vertex (a face's degenerate loop, a cone's apex).
    Vertex(u64),
}

/// An edge of a held body: its id and its start and end vertices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeldEdge {
    pub id: u64,
    pub vertices: [u64; 2],
}

/// The history of the operation that made a held body, in kernel ids ([`HeldBody::history`]):
/// each face and edge of the body by its id in [`HeldBody::topology`], with what it came from.
/// Origins name the operands' faces and edges by the operands' own ids: a held operand's ids in
/// its kernel's topology, a solidcore operand's its record indices. The router renumbers it all
/// into canonical indices through the walk of each body's topology, so no kernel's ids reach a
/// name. An origin's id must fit a `usize`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeldHistory {
    /// How many operands the operation had.
    pub operands: usize,
    /// Each face of the body, by its id, and where it came from.
    pub faces: Vec<(u64, FaceProv)>,
    /// Each edge of the body, by its id, and where it came from. The faces an edge separates are
    /// the topology's, so they are not given.
    pub edges: Vec<(u64, Vec<EdgeOrigin>)>,
}

/// The surface a face of a held body lies on ([`HeldBody::face_surface`]), with the defining
/// numbers of an analytic one. Directions are unit vectors; the router checks the numbers (a
/// radius more than 0, a half-angle between 0 and a right angle, every number finite) and takes
/// a surface whose numbers are out of range as [`HeldSurface::Other`] where a kind is asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HeldSurface {
    /// A plane: a point on it, and its normal out of the material as the face is used.
    Plane { point: [f64; 3], normal: [f64; 3] },
    /// A cylinder: a point on its axis, the axis, the radius.
    Cylinder { origin: [f64; 3], axis: [f64; 3], radius: f64 },
    /// A cone: its apex, its axis pointing from the apex into the cone, its half-angle (radians).
    Cone { apex: [f64; 3], axis: [f64; 3], half_angle: f64 },
    /// A sphere: its centre and radius.
    Sphere { center: [f64; 3], radius: f64 },
    /// A torus: the centre of its ring, its axis, the ring (major) and tube (minor) radii. A face
    /// the kernel holds as a spline or a blend that is a torus (a constant-radius round) is one.
    Torus { center: [f64; 3], axis: [f64; 3], major: f64, minor: f64 },
    /// A B-spline or NURBS surface that is none of the above. A flat face held as a B-spline is
    /// one too: the kernel's own kind for the face is given, not the face's shape.
    Spline,
    /// Any other surface (a blend or sweep held by its definition that is not a torus, a profile
    /// revolved and placed), or an analytic one whose outward side or numbers the kernel could
    /// not read.
    Other,
}

/// A hole's run-on column ([`HeldBody::faces_clear_of_run_on`]): the cylinder of `radius` about
/// the axis from `origin` along the unit `normal` up to `top`, the part of it more than
/// `plane_limit` along `normal`, within the box from `column_min` to `column_max`; each face's
/// bound is grown by `margin` and the face's own tolerance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunOnColumn {
    pub origin: [f64; 3],
    pub normal: [f64; 3],
    pub radius: f64,
    pub top: f64,
    pub column_min: [f64; 3],
    pub column_max: [f64; 3],
    pub plane_limit: f64,
    pub margin: f64,
}

/// Where a ray first meets a held body ([`HeldBody::fire_rays`]), in the kernel's ids
/// ([`HeldTopology`]): the face (where the ray passes through an edge or a vertex, the one of its
/// faces that turns most toward the ray), the edge or the vertex it passes through, the point on
/// the ray, the face's outward unit normal there and the distance along the ray.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeldRayPick {
    pub face: u64,
    pub edge: Option<u64>,
    pub vertex: Option<u64>,
    pub point: [f64; 3],
    pub normal: [f64; 3],
    pub depth: f64,
}

/// The plane a flat face of a held body lies on ([`HeldBody::face_plane`]), with its frame: a
/// point on it, and two unit directions in it at a right angle whose cross product points out
/// of the material as the face is used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeldPlane {
    pub origin: [f64; 3],
    pub x: [f64; 3],
    pub y: [f64; 3],
}

/// The curve an edge of a held body runs on, over the edge ([`HeldBody::edge_curve`]): the
/// parameter range the edge covers, and the curve's points and tangents in it. The parameter is
/// the kernel's own (any monotone parameter along the edge will do): the router asks only for
/// points, tangents and the range, never compares parameters across kernels.
pub trait HeldCurve: Send + Sync + std::fmt::Debug {
    /// The edge's parameter range, from its start vertex to its end vertex as the edge runs.
    fn interval(&self) -> [f64; 2];

    /// The curve's point at `t`. `None` where it has none (`t` not finite, say).
    fn point(&self, t: f64) -> Option<[f64; 3]>;

    /// The curve's unit tangent at `t`, along the edge's parameter. `None` where the curve has
    /// none: it stops there (a pole), or a value is not finite.
    fn tangent(&self, t: f64) -> Option<[f64; 3]>;

    /// What kind of curve it is, with the defining numbers of a circle. The default,
    /// [`HeldCurveKind::Other`], has the router read the curve by its points alone.
    fn kind(&self) -> HeldCurveKind {
        HeldCurveKind::Other
    }

    /// The curve's exact definition over the edge, in the exchange form a body crosses kernels
    /// in ([`crate::ExactEdge`]'s curves): what projecting the edge exactly onto a sketch plane
    /// reads. The default, `None`, has the router read the record for it.
    fn exact(&self) -> Option<EdgeExact> {
        None
    }
}

/// A held body made ready for exact queries ([`HeldBody::queries`]): what the router's `Query`
/// asks of a body, each answered as solidcore's record queries answer it ([`crate::Queries`]),
/// in the kernel's ids ([`HeldTopology`]) and on its own edge and face parameters. The router
/// makes one for a run of queries and asks it only through these methods, so the body's record
/// is not made for them. Each method's "no answer" is the query's own (`None`, `false`, empty).
pub trait HeldQueries {
    /// Edge `edge`'s point and derivative at `t` on its parameter.
    fn edge_at(&self, edge: u64, t: f64) -> Option<([f64; 3], [f64; 3])>;

    /// Edge `edge`'s interval on its parameter, from its start vertex to its end vertex.
    fn edge_interval(&self, edge: u64) -> Option<[f64; 2]>;

    /// The faces edge `edge` bounds, once for each time a loop uses it.
    fn edge_faces(&self, edge: u64) -> Vec<u64>;

    /// Whether edge `edge` is a straight line, as the kernel holds its curve.
    fn edge_is_line(&self, edge: u64) -> bool;

    /// Points of edge `edge` from its start to its end, each with its parameter, as many as keep
    /// the curve within `sag` mm of the chords between them (a sample, not a bound).
    fn edge_points(&self, edge: u64, sag: f64) -> Option<Vec<(f64, [f64; 3])>>;

    /// The stretches of the body's edges on its outline seen along `view` (a unit vector toward
    /// the viewer), for a body of size `size` (mm), edge by edge; each stretch's `edge` is the
    /// kernel's id.
    ///
    /// # Errors
    /// The kernel's refusal.
    fn outline_stretches(&self, view: [f64; 3], size: f64) -> Result<Vec<crate::query::OutlineStretch>, crate::query::QueryRefused>;

    /// How far `point` is from edge `edge`.
    fn edge_distance(&self, edge: u64, point: [f64; 3], sag: f64) -> Option<f64>;

    /// The parameters on face `face` of `point`, a point within `accept` mm of its surface.
    fn face_uv(&self, face: u64, point: [f64; 3], accept: f64) -> Option<[f64; 2]>;

    /// Face `face`'s unit normal at its parameters `uv`, out of the material.
    fn face_normal(&self, face: u64, uv: [f64; 2]) -> Option<[f64; 3]>;

    /// Exact point on face `face`'s parameter surface at `uv`.
    fn face_point(&self, face: u64, uv: [f64; 2]) -> Option<[f64; 3]>;

    /// Whether `point` lies on face `face`: within `accept` mm of its surface, and inside its
    /// loops or within `accept` mm of one of them.
    fn face_contains(&self, face: u64, point: [f64; 3], accept: f64) -> bool;

    /// The faces `point` lies on, nearest first, each with how far `point` is from it.
    fn faces_at(&self, point: [f64; 3], accept: f64) -> Vec<(f64, u64)>;

    /// The faces that face against the curves `samples` lie on, ascending by the router's
    /// numbering: each sample a point on a curve and its direction there, a face through it
    /// meant to face along that direction crossed with `normal`.
    fn faces_against(&self, normal: [f64; 3], samples: &[([f64; 3], [f64; 3])], accept: f64) -> Vec<u64>;

    /// Where the ray from `origin` along `direction` meets the faces ahead of it, no further than
    /// `reach`: each meeting's distance, face and point, nearest first.
    ///
    /// # Errors
    /// The first face it cannot meet exactly and may reach.
    fn ray(&self, origin: [f64; 3], direction: [f64; 3], accept: f64, reach: f64) -> Result<Vec<(f64, u64, [f64; 3])>, u64>;

    /// As [`HeldQueries::ray`], answering what it can: every meeting it is sure of, nearest
    /// first, and the first face it could not test, if any.
    fn ray_known(&self, origin: [f64; 3], direction: [f64; 3], accept: f64, reach: f64) -> (Vec<(f64, u64, [f64; 3])>, Option<u64>);

    /// As [`HeldQueries::ray_known`], for a short ray through a wall: a kernel that can enclose
    /// where the ray meets a face it cannot meet exactly may answer more. Every meeting given is
    /// certain here too. By default [`HeldQueries::ray_known`]'s answer.
    fn ray_known_in_segment(&self, origin: [f64; 3], direction: [f64; 3], accept: f64, reach: f64) -> (Vec<(f64, u64, [f64; 3])>, Option<u64>) {
        self.ray_known(origin, direction, accept, reach)
    }

    /// Whether cylinder face `face`'s parameters put the angle round its axis in `v` and its
    /// axial coordinate in `u`. `None` when `face` is not a cylinder or cannot be read.
    fn cylinder_angle_in_v(&self, face: u64) -> Option<bool>;

    /// The axial extent of cylinder face `face`'s boundary edges along its axis from its frame's
    /// origin, computed to within `tolerance` mm, with whether every edge met `tolerance`
    /// ([`crate::Queries::query_cylinder_axial_extent`]).
    fn cylinder_axial_extent(&self, face: u64, tolerance: f64) -> Option<crate::query::AxialExtent>;

    /// Nearest point on the body's analytic faces strictly inside the ball about `center` of
    /// radius `radius`, and the untested non-analytic faces whose enclosing boxes may enter it.
    fn closest_in_ball_known(&self, center: [f64; 3], radius: f64, accept: f64) -> (Option<(f64, u64, [f64; 3])>, Vec<u64>);

    /// Whether manifold edge `edge` meets its two adjacent faces outward (`Some(true)`, convex) or
    /// inward (`Some(false)`, concave) by more than `min_angle_rad` radians; `None` when it cannot
    /// be classified.
    fn sharp_edge_side(&self, edge: u64, min_angle_rad: f64, accept: f64) -> Option<bool>;

    /// Parameter spans `[t_lo, t_hi]` along manifold edges whose adjacent faces meet convexly by
    /// more than `min_angle_rad` radians.
    fn sharp_convex_edges(&self, min_angle_rad: f64, accept: f64) -> Vec<(u64, [f64; 2])>;

    /// Whether `p` lies within `margin` mm of any edge span `(edge, [t_lo, t_hi])` in `edges`.
    fn point_near_edges(&self, edges: &[(u64, [f64; 2])], p: [f64; 3], margin: f64) -> bool;
}

/// What an edge's curve is as a datum ([`HeldBody::edge_datum`]), as the kernel's datum
/// constructions read it: its line (a point on it and its unit direction) when it is straight,
/// its circle (centre, unit axis, radius) when it is one; `None` for what it is not.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeDatum {
    pub line: Option<crate::datum::Line>,
    pub circle: Option<(crate::Vec3, crate::Vec3, f64)>,
}

/// An edge's curve, exactly, in the exchange form ([`HeldCurve::exact`], and the router's
/// `Body::edge_exact` for any body).
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeExact {
    /// What the curve is: a line, circle, ellipse, B-spline or NURBS curve, by its own numbers.
    pub curve: Curve,
    /// The B-spline or NURBS curve the kernel takes the edge's parameter on, when that is not
    /// `curve`'s own (a circle held as a rational B-spline): `interval` is in its parameter then.
    /// `None`: `interval` is in `curve`'s own parameter.
    pub form: Option<Curve>,
    /// The edge's interval, min < max, from its start vertex (at min) to its end vertex.
    pub interval: [f64; 2],
}

impl EdgeExact {
    /// The curve `interval` is in the parameter of: `form` when given, else `curve`.
    pub fn parameters(&self) -> &Curve {
        self.form.as_ref().unwrap_or(&self.curve)
    }
}

/// A face's surface, exactly, in the exchange form ([`HeldBody::face_exact`], and the router's
/// `Body::face_exact` for any body): what comparing a free-form face with another reads.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceExact {
    /// What the surface is: a plane, cylinder, B-spline or NURBS surface, a blend, by its own
    /// numbers.
    pub surface: Surface,
    /// The B-spline or NURBS surface the kernel takes the face's parameters on, when that is not
    /// `surface`'s own (a cylinder held as a rational B-spline, a blend's own net). `None`: the
    /// face is parameterised on `surface`.
    pub form: Option<Surface>,
}

/// A held body's volume, area and centre, as its kernel integrates them on its exact faces
/// ([`HeldBody::mass`]): a sheet's volume is 0, its area its faces', its centre theirs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeldMass {
    /// The volume (mm³) of its material.
    pub volume: f64,
    /// The area (mm²) of its faces.
    pub area: f64,
    /// The centre of its material (of its faces, for a sheet).
    pub centroid: [f64; 3],
}

/// What a kernel's own validity check says of a body it holds ([`HeldBody::check`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Validity {
    /// The body passes: every face, edge and vertex holds together within its tolerances.
    Valid,
    /// The body fails, and why, in the check's own words (the tests that failed).
    Invalid(String),
}

/// A fillet radius along an edge, or a chain of edges ([`HeldKernel::fillet_variable`]): a
/// clamped B-spline of the position along it (0 at the end the round starts from, 1 at the
/// other), given by its degree, knots and control radii.
#[derive(Clone, Debug, PartialEq)]
pub struct RadiusLaw {
    pub degree: usize,
    pub knots: Vec<f64>,
    pub radii: Vec<f64>,
}

/// The radius law a tapered round takes on one edge where the constant radius has no room
/// ([`HeldKernel::fillet_tapered`]): `law` from the edge's end nearest `start`.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeTaper {
    pub start: crate::Vec3,
    pub law: RadiusLaw,
}

/// How a tangent chain walks ([`HeldBody::edge_chain`]), angles in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChainAngles {
    /// Edges meeting at a shared vertex at less than this continue one another.
    pub join: f64,
    /// An edge whose faces meet at less than this all along it is smooth, with nothing to round:
    /// it ends a chain. It also decides an edge's convexity at a vertex.
    pub smooth: f64,
    /// Whether the chain stops at a vertex where the crease of two curved faces closes (two
    /// tubes mitred meet along an ellipse whose crease closes where they are tangent).
    pub stop_where_creases_close: bool,
}

/// How a morph carries a body from one surface onto another ([`HeldKernel::morph`]).
#[derive(Clone, Debug, PartialEq)]
pub struct HeldMorph {
    /// The direction points are projected along onto the base surface; `None`: closest point
    /// (along the normal).
    pub along: Option<[f64; 3]>,
    /// Whether the offset from the base surface is carried as the 3D vector it is
    /// (`P + (S_target - S_base)`), rather than as the signed distance along the target
    /// surface's normal.
    pub translate: bool,
    /// How far the deformation goes: 1 the full target surface, 0 none.
    pub scale: f64,
    /// Reverse the normalised `u` between the base and target surfaces.
    pub flip_u: bool,
    /// Reverse the normalised `v` between them.
    pub flip_v: bool,
    /// Swap the normalised `(u, v)` between them.
    pub swap_uv: bool,
    /// The refitting tolerance, in mm.
    pub tolerance: f64,
    /// The faces of the body to deform (the kernel's ids); `None`: the whole body.
    pub faces: Option<Vec<u64>>,
}

/// What splits a body a kernel holds ([`HeldKernel::split_faces`], [`HeldKernel::split_body`],
/// [`HeldKernel::trim_keep`]): [`crate::SplitTool`] with a tool body named the way the kernel
/// names it, by its own face ids.
#[derive(Clone, Copy, Debug)]
pub enum HeldSplitTool<'a> {
    /// A plane (unbounded).
    Plane(crate::Plane),
    /// The surface of face `face` (its id in [`HeldBody::topology`]) of `body`, a body the same
    /// kernel holds, extended, as [`crate::SplitTool::Face`] says.
    Face {
        /// The body the face is on.
        body: &'a dyn HeldBody,
        /// The face, by the kernel's id.
        face: u64,
    },
    /// Sketch curves (chains of segments in `plane`) swept along `along` (none: the plane's
    /// normal), as [`crate::SplitTool::Curves`] says.
    Curves {
        /// The sketch plane.
        plane: crate::Plane,
        /// The chains of segments.
        curves: &'a [Vec<crate::Seg2>],
        /// The direction they are swept along.
        along: Option<crate::Vec3>,
        /// Which segments carry on the one before as one curve, as
        /// [`crate::SplitTool::Curves`] says.
        one_curve: &'a [Vec<bool>],
    },
    /// Curves in space, each swept along its own direction, as [`crate::SplitTool::Curves3d`]
    /// says.
    Curves3d {
        /// The curves, each with its sweep direction.
        wires: &'a [crate::SweptCurve],
    },
}

/// How hard a kernel works to prove the geometry it builds: the design's "Certify geometry"
/// setting. A kernel whose constructions approximate an exact definition (a blend's net, a corner
/// patch, an offset sheet) either proves each approximation within its bound ([`Rigor::Certified`],
/// the default) or decides it by sampling the definition, faster ([`Rigor::Fast`]), and reports
/// the faces so built as [`Certainty::Unchecked`]. A kernel that has nothing to prove ignores it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rigor {
    /// Sampled, not proved: several times faster where the proofs are the cost.
    Fast,
    /// Every approximation proved within its bound.
    #[default]
    Certified,
}

/// How sure a kernel is of one face's geometry: whether the bound of its approximation of the
/// face's exact definition is proved ([`HeldBody::prove`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Certainty {
    /// Proved within the bound it was built with (or exact, with nothing to approximate).
    Proved,
    /// Proved, within a looser bound than it was built with, which it now carries.
    Checked,
    /// Built with [`Rigor::Fast`]: its bound sampled, not proved.
    Unchecked,
}

/// A held body in its kernel's own serialised form, for the model cache ([`HeldBody::store`]),
/// which the router tags with the kernel's name. A build reads it back only through that kernel,
/// and only from the same version of it; any other build replays the design's timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredBody {
    /// The version of the kernel that wrote it.
    pub version: String,
    /// The body as the kernel writes it.
    pub bytes: Vec<u8>,
}

/// What kind of curve an edge of a held body runs on ([`HeldCurve::kind`]): the kernel's own
/// kind for the curve, not its shape (a straight B-spline is a spline).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HeldCurveKind {
    /// A straight line.
    Line,
    /// Straight pieces end to end.
    Polyline,
    /// A circle, or an arc of one: its centre, the unit axis the edge turns counter-clockwise
    /// about from its start to its end, its radius, and the angle the edge spans (radians, a
    /// full turn for a closed edge).
    Circle { center: [f64; 3], axis: [f64; 3], radius: f64, span: f64 },
    /// An ellipse, or an arc of one.
    Ellipse,
    /// A B-spline or NURBS curve that is none of the above.
    Spline,
    /// Any other curve (a traced intersection of two surfaces), or one whose kind is not given.
    Other,
}

/// A body a kernel holds in its own form, object-safe so the router can keep any kernel's body
/// behind one handle.
pub trait HeldBody: Send + Sync + std::fmt::Debug + 'static {
    /// The kernel holding the body.
    fn backend(&self) -> BackendId;

    /// The body as a record in canonical order, with the history that made it. Called once per
    /// body at most: the router keeps what it gives.
    fn export(&self) -> Result<Exported, BackendError>;

    /// The body's own form, for the kernel's adapter to find its own type again.
    fn as_any(&self) -> &dyn std::any::Any;

    /// What the kernel has to say about the operation that made this body, for the user to read:
    /// none by default. The router reads it once, when it takes the body over from that operation,
    /// and the feature keeps it with its own warnings. A body only moved, copied or read back from a
    /// file has none of its own.
    fn notes(&self) -> Vec<crate::Note> {
        Vec::new()
    }

    /// The body in scx's neutral model, for another kernel to take over
    /// ([`HeldKernel::from_neutral`]): faces and edges by this body's ids
    /// ([`HeldBody::topology`]), and what the model does not hold of it by name. `None`: the
    /// kernel does not write the model.
    #[allow(clippy::wrong_self_convention)]
    fn to_neutral(&self) -> Option<Result<crate::NeutralBody, BackendError>> {
        None
    }

    /// The body's tight box, `[min, max]`: the exact box of its faces, edges and vertices, as
    /// an exact measure of the body gives it (a box worked out from control points is not
    /// tight). `None`: the router measures the record's.
    fn bounds(&self) -> Option<[[f64; 3]; 2]> {
        None
    }

    /// The body's tolerance (mm): how far apart two of its points may be and still be one, as
    /// the record it exports holds it. `None`: the router reads the record's.
    fn tolerance(&self) -> Option<f64> {
        None
    }

    /// How many faces and edges the body has, numbered as in its record. `None`: the router
    /// counts the record's.
    fn counts(&self) -> Option<(usize, usize)> {
        None
    }

    /// Whether the body is a sheet: an edge of it bounds one face only. `None`: the router reads
    /// the record's edges.
    fn is_sheet(&self) -> Option<bool> {
        None
    }

    /// The bytes the kernel keeps for the body's geometry: its surfaces, curves and points (a
    /// spline its knots, weights and control points), for the evaluation cache's byte budget,
    /// which charges the body its topology besides. A body with large spline faces (a modelled
    /// thread) must cost what its splines hold, or the budget binds far from where the memory
    /// goes. `None`: the kernel gives no figure, and the body is charged its topology alone.
    fn geometry_bytes(&self) -> Option<usize> {
        None
    }

    /// The body's triangles, no facet standing off its surface by more than `chord` (mm), nor
    /// turning more than `angle` (radians) where one is given. `None`: the router meshes the
    /// record.
    fn tessellate(&self, _chord: f64, _angle: Option<f64>) -> Option<Result<HeldMesh, BackendError>> {
        None
    }

    /// The body's display plan at the same tolerances as [`HeldBody::tessellate`]: every face's
    /// triangulation in its own parameters with the surfaces to evaluate it on
    /// ([`cad_mesh::DisplayPlan`]), so a GPU viewport evaluates the surfaces itself. Faces are
    /// numbered as the record the body exports numbers them; a plan of a kernel that names
    /// faces by its own ids ([`HeldBody::topology`]) is not used. `None`: the kernel gives no
    /// plan, and the viewport draws the body's triangles.
    fn display_plan(&self, _chord: f64, _angle: Option<f64>) -> Option<Result<std::sync::Arc<dyn cad_mesh::DisplayPlan>, BackendError>> {
        None
    }

    /// One session of queries on the body ([`crate::BodyProbe`]: where rays meet it, a face's
    /// outward normal, whether a point lies on a face, which side of its material a point is on,
    /// a mating wall's scan), answered by this kernel on its own form: `f` is called once with
    /// the session. What `Probes::probe` asks for a body this kernel holds. `None`: this kernel
    /// gives no probe session, and the probe is refused as not supported by it; the router
    /// never reads the body back as another kernel's form to probe it.
    fn probe(&self, _call: &'static str, _f: &mut dyn FnMut(&mut dyn crate::BodyProbe)) -> Option<Result<(), BackendError>> {
        None
    }

    /// The faces the ray from `origin` along `direction` meets, nearest first. A kernel that
    /// gives its topology ([`HeldBody::topology`]) names each face by its id there, which the
    /// router numbers; one that gives none, by its index in the record it exports. `None`: the
    /// router asks the record.
    fn ray(&self, _origin: [f64; 3], _direction: [f64; 3]) -> Option<Result<Vec<FaceHit>, BackendError>> {
        None
    }

    /// Where each of `rays` (`(origin, unit direction)`, finite) first meets the body in front of
    /// its origin, on the exact faces, edges and vertices at the body's tolerance, in order: each
    /// ray's own answer (`Ok(None)`: it meets nothing) or error. What picking a face by a ray asks
    /// when the edge or vertex passed through and the outward normal matter. `None`: the router
    /// fires them at the record's.
    fn fire_rays(&self, _rays: &[([f64; 3], [f64; 3])]) -> Option<Vec<Result<Option<HeldRayPick>, BackendError>>> {
        None
    }

    /// Where `point` is: in the material, outside it, or on a face within the body's
    /// tolerance, the face named as [`HeldBody::ray`] names it. `None`: the router asks the
    /// record.
    fn classify(&self, _point: [f64; 3]) -> Option<Result<ClassifiedPoint, BackendError>> {
        None
    }

    /// What a pick at `point` within `tolerance` of an edge means for an extrusion along
    /// `direction` ([`crate::points::EdgeEnd`]). Name the face as [`HeldBody::ray`] does.
    /// `None` lets the record answer. A refusal stands, as does a pick on no edge.
    fn edge_end(&self, _point: [f64; 3], _direction: [f64; 3], _tolerance: f64) -> Option<Result<crate::points::EdgeEnd, BackendError>> {
        None
    }

    /// Where `point` is, without naming a face: in the material, outside it, or within the
    /// body's tolerance of its boundary. What a test of which side a point lies on asks
    /// (`Body::classify_point`) when [`HeldBody::classify`] gives no answer. `None`: the router
    /// asks the record.
    fn point_class(&self, _point: [f64; 3]) -> Option<Result<crate::body_values::PointClass, BackendError>> {
        None
    }

    /// [`HeldBody::point_class`] of each of `points` (two or more), in order, in one call, so the
    /// kernel can make what it searches the body with once for all of them. The first point it
    /// cannot classify fails them all. `None`: the router asks the record.
    fn point_classes(&self, _points: &[[f64; 3]]) -> Option<Result<Vec<crate::body_values::PointClass>, BackendError>> {
        None
    }

    /// The point of face `face` (its [`HeldTopology`] id) nearest `point`, when `point` lies on
    /// that face itself within `tolerance` (mm), on its exact surface and trim; `Ok(None)` when it
    /// does not. What snapping a hole's start onto the face it lies on asks. `None`: the router
    /// reads the record's.
    fn point_on_face(&self, _face: u64, _point: [f64; 3], _tolerance: f64) -> Option<Result<Option<[f64; 3]>, BackendError>> {
        None
    }

    /// [`HeldBody::point_on_face`] against the face's outer trim loop alone: over an opening in
    /// the face (the mouth of a bore) but not past its edge. What a hole started over the mouth
    /// of a bore asks. `None`: the router reads the record's.
    fn point_within_face_outline(&self, _face: u64, _point: [f64; 3], _tolerance: f64) -> Option<Result<Option<[f64; 3]>, BackendError>> {
        None
    }

    /// Whether every face of the body is proved to lie clear of `column`: disjoint from its box,
    /// wholly at or below its plane limit, or radially clear of its cylinder. `Ok(false)` for any
    /// doubt. What a hole's run-on check asks before cutting the body with the column (#2974).
    /// `None`: the router proves it on the record.
    fn faces_clear_of_run_on(&self, _column: &RunOnColumn) -> Option<Result<bool, BackendError>> {
        None
    }

    /// The unit normal of face `face` (its [`HeldTopology`] id) at `point`, a point of that face,
    /// pointing out of the material (for a face of a sheet, to the side its surface faces), on the
    /// exact face; `Ok(None)` for a point off the face. `Err(Invalid)` where the face has no normal
    /// there (a pole, an apex) or no side that faces out. What a hole's direction from the face it
    /// starts on asks. `None`: the router reads the record's.
    fn face_normal_at(&self, _face: u64, _point: [f64; 3]) -> Option<Result<Option<[f64; 3]>, BackendError>> {
        None
    }

    /// Which sides of the plane through `point` with normal `normal` immediately enter the
    /// body's material, decided on the exact faces. What a hole or a spot face asks of the
    /// bodies its start touches. `None`: the router reads the record's.
    fn material_sides_at(&self, _point: [f64; 3], _normal: [f64; 3]) -> Option<Result<crate::body_values::MaterialSides, BackendError>> {
        None
    }

    /// The body cut into parts, one per group of `groups`: each group lists lumps by position
    /// among the material regions of [`HeldBody::topology`] (the regions past the infinite one
    /// that are not voids, in its order, which is the canonical order's), and its part is those
    /// lumps with the voids inside them. Each part is held by this kernel, with its history over
    /// `[self]` (every face and edge from the one of this body it is, kept). The router checks
    /// every position is a lump before it asks. `None`: the router cuts the record.
    fn parts(&self, _groups: &[Vec<usize>]) -> Option<Result<Vec<std::sync::Arc<dyn HeldBody>>, BackendError>> {
        None
    }

    /// Edge `edge`'s curve as a datum: its line, its circle ([`EdgeDatum`]). What a datum
    /// axis or point on a model edge reads. `None`: the router reads the record's.
    fn edge_datum(&self, _edge: u64) -> Option<Result<EdgeDatum, BackendError>> {
        None
    }

    /// How the body's lumps meet (positions as in [`HeldBody::parts`], the lower first): each pair
    /// that shares a face, an edge or a vertex, with the most it shares. Pairs not listed are
    /// apart. `None`: the router reads the record's.
    fn region_contacts(&self) -> Option<Result<Vec<solidcore_record::brep::part::RegionContact>, BackendError>> {
        None
    }

    /// The body's topology in the kernel's own ids, which the router numbers into canonical
    /// order with no record. `None`: the router reads the record's.
    fn topology(&self) -> Option<Result<HeldTopology, BackendError>> {
        None
    }

    /// The history of the operation that made the body, in kernel ids ([`HeldHistory`]). `None`:
    /// the kernel reports none, and the body has no history.
    fn history(&self) -> Option<Result<HeldHistory, BackendError>> {
        None
    }

    /// The surface face `face` (its id in [`HeldBody::topology`]) lies on. `None`: the router
    /// reads the record's.
    fn face_surface(&self, _face: u64) -> Option<Result<HeldSurface, BackendError>> {
        None
    }

    /// The points of face `face`'s surface (its id in [`HeldBody::topology`]) nearest each of
    /// `points`, in order: on the surface as it runs over the face's parameter box, not held to
    /// the face's trims, each searched from the middle of that box; `None` for a point the kernel
    /// finds no nearest for. What checking a reopened face against its saved shape at points
    /// spread over it asks. `None`: the router reads the record's.
    fn face_surface_points(&self, _face: u64, _points: &[[f64; 3]]) -> Option<Result<Vec<Option<[f64; 3]>>, BackendError>> {
        None
    }

    /// Where vertex `vertex` (its id in [`HeldBody::topology`]) is. `None`: the router reads the
    /// record's.
    fn vertex_point(&self, _vertex: u64) -> Option<Result<[f64; 3], BackendError>> {
        None
    }

    /// The plane face `face` (its id in [`HeldBody::topology`]) lies on, with its frame, when the
    /// face is flat: a plane, or a B-spline face the kernel finds flat. `Some(Ok(None))`: the face
    /// is not flat. `None`: the router reads the record's.
    fn face_plane(&self, _face: u64) -> Option<Result<Option<HeldPlane>, BackendError>> {
        None
    }

    /// The plane a sketch on face `face` (its id in [`HeldBody::topology`]) lies in, for New
    /// Sketch's picker: [`HeldBody::face_plane`]'s answer, and also a blend or a surface of
    /// revolution the kernel finds flat (a disc kept as a revolution), which that query leaves
    /// out so its other callers keep their answers. `Some(Ok(None))`: not flat. `None`: the
    /// router reads the record's (and when the kernel was stopped before it decided).
    fn sketch_plane(&self, _face: u64) -> Option<Result<Option<HeldPlane>, BackendError>> {
        None
    }

    /// The curve edge `edge` (its id in [`HeldBody::topology`]) runs on, over the edge. `None`:
    /// the router reads the record's.
    fn edge_curve(&self, _edge: u64) -> Option<Result<Box<dyn HeldCurve>, BackendError>> {
        None
    }

    /// The UV curve of one edge use, by face id and zero-based loop and use positions in
    /// [`HeldBody::topology`] order. `None` if unavailable, without exporting the body.
    fn use_curve_info(&self, _face: u64, _loop_index: usize, _use_index: usize) -> Option<UseCurveInfo> {
        None
    }

    /// The same use as [`HeldBody::use_curve_info`], evaluated at the edge's parameter
    /// regardless of loop direction. `None` if unavailable, without exporting the body.
    ///
    /// The answer is in the (u, v) the face is parameterised on: of `form` where
    /// [`HeldBody::face_exact`] gives one, else of `surface`. The two can differ, as an angle and
    /// a spline parameter do round a cylinder. It stays on this use's own branch, so the two uses
    /// of a seam lie a period apart; it is not folded back into one period.
    fn use_curve_uv(&self, _face: u64, _loop_index: usize, _use_index: usize, _parameter: f64) -> Option<[f64; 2]> {
        None
    }

    /// The body in the kernel's own serialised form, for the model cache: what the same version
    /// of the kernel reads back as this body exactly, its faces, edges and vertices numbered as
    /// they are. `None`: the router stores the body's record.
    fn store(&self) -> Option<Result<StoredBody, BackendError>> {
        None
    }

    /// The body as a design keeps it where no step can build it again: a linked design's body, or
    /// one after Remove History. Unlike what [`HeldBody::store`] gives, every later version of the
    /// kernel reads it ([`HeldKernel::read_form`]) as this body, with its faces numbered as they are, or
    /// refuses it by name with the reason: it never gives another body for it. `None`: the kernel has
    /// no such form, and the body's record is kept.
    fn write_form(&self) -> Option<Result<crate::KernelForm, BackendError>> {
        None
    }

    /// The body's volume, area and box, each with how far off it can be, or without what the kernel
    /// can't bound. They are kept with [`HeldBody::write_form`]'s text and asked again of the body read
    /// back: a difference beyond both errors is a warning that names the body. `None`: nothing is
    /// compared.
    fn measures(&self) -> Option<Result<crate::FormMeasures, BackendError>> {
        None
    }

    /// The surface face `face` (its id in [`HeldBody::topology`]) lies on, exactly, in the
    /// exchange form. `None`: the router reads the record's.
    fn face_exact(&self, _face: u64) -> Option<Result<FaceExact, BackendError>> {
        None
    }

    /// A box `[[u0, u1], [v0, v1]]` on the parameters of face `face` (its id in
    /// [`HeldBody::topology`]) that holds the whole face, each side in ascending order. The
    /// parameters are those of the surface [`HeldBody::face_exact`] gives ([`FaceExact::form`]
    /// where there is one, else [`FaceExact::surface`]). The box may be larger than the face, or
    /// fit it tightly: a caller that needs the tight size works it out from the face's edges.
    /// `None`: the router reads the record's.
    fn face_domain(&self, _face: u64) -> Option<Result<[[f64; 2]; 2], BackendError>> {
        None
    }

    /// The body made ready for exact queries ([`HeldQueries`]), once for a run of them. `None`:
    /// the router makes the record ready for them instead.
    fn queries(&self) -> Option<Result<Box<dyn HeldQueries + '_>, BackendError>> {
        None
    }

    /// Which way face `face` (its id in [`HeldBody::topology`]) faces: `true` when its normal
    /// out of the material, as the body uses the face, is the normal of the surface
    /// [`HeldBody::face_exact`] gives (`FaceExact::surface`, by its own parameters), `false`
    /// when it is the reverse. `None`: the router reads the record's.
    fn face_sense(&self, _face: u64) -> Option<Result<bool, BackendError>> {
        None
    }

    /// Edge `edge`'s tolerance (mm): how far its curve may stand off the faces it bounds and its
    /// vertices, as the record it exports holds it. `None`: the router reads the record's.
    fn edge_tolerance(&self, _edge: u64) -> Option<Result<f64, BackendError>> {
        None
    }

    /// Vertex `vertex`'s tolerance (mm): how far the edges that meet there may end from its point,
    /// as the record it exports holds it. `None`: the router reads the record's.
    fn vertex_tolerance(&self, _vertex: u64) -> Option<Result<f64, BackendError>> {
        None
    }

    /// How far the body's kernel lets a piece of a planar edge it reads as a line or an arc lie
    /// from the edge's curve (mm), at the body's size: the tolerance an application compares a
    /// projected edge's ends with. `None`: its kernel gives none.
    fn planar_edges_tolerance(&self) -> Option<Result<f64, BackendError>> {
        None
    }

    /// The body moved by the rigid motion `matrix` (4x4, by columns: rotation, then translation),
    /// held by the kernel: every face, edge and vertex where the move took it, numbered as they
    /// are here, so the move's history is the identity. A kernel gives it only when it moves the
    /// body exactly (a placed copy of a part reads as the part read, moved). `None`: the router
    /// moves the record.
    fn moved(&self, _matrix: [[f64; 4]; 4]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The body under the affine `matrix` (4x4, by columns) the router does not move as a rigid
    /// motion ([`HeldBody::moved`]): a mirror image, a scaling or a shear. Held by the kernel,
    /// with its history over `[self]`
    /// (each face from the face it is: a mirror image may number them afresh). What Mirror and a
    /// scaled copy ask. `None`: the router maps the record.
    fn transformed(&self, _matrix: [[f64; 4]; 4]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The body's volume, area and centre, integrated by its kernel on its exact faces: what
    /// measuring the body reads. `None`: the router integrates the record's (a fallback for a
    /// kernel outside solidcore).
    fn mass(&self) -> Option<Result<HeldMass, BackendError>> {
        None
    }

    /// The exact area (mm²) of face `face` (its [`HeldTopology`] id), as trimmed, to within
    /// `accuracy` of it (relative), `Ok(None)` when the kernel cannot tell: what telling a face of
    /// no area from a sliver asks. `None`: the router integrates the record's.
    fn face_area(&self, _face: u64, _accuracy: f64) -> Option<Result<Option<f64>, BackendError>> {
        None
    }

    /// Where the line through `through` along `direction` meets face `face` (its [`HeldTopology`]
    /// id), on the exact trimmed face, never its display triangles: the meeting nearest `through`,
    /// on either side of it. `Ok(None)` when the line misses the face or runs along it. What a
    /// place on a face following the face along its own axis asks (a hole's point on a face an
    /// edit moved). `None`: the router meets the record's.
    fn face_line_hit(&self, _face: u64, _through: [f64; 3], _direction: [f64; 3]) -> Option<Result<Option<[f64; 3]>, BackendError>> {
        None
    }

    /// Face `face`'s level (its [`HeldTopology`] id) along `direction`, measured from `origin`,
    /// with the face's own tolerance, when it is a plane square to `direction`; `Ok(None)` when it
    /// is not. What an extrude ended at a picked face (To Object) asks. `None`: the router reads
    /// the record's.
    fn face_square_level(&self, _face: u64, _direction: [f64; 3], _origin: [f64; 3]) -> Option<Result<Option<crate::SquareFaceLevel>, BackendError>> {
        None
    }

    /// The kernel's own full validity check of the body: what the router asks of a body a
    /// feature keeps (the check at the end of a feature). `faces`: the faces to check, by
    /// [`HeldTopology`] id (`None`: the whole body; a kernel may check the whole body anyway).
    /// `rigor`: the rigor the work runs at (the session's), as the kernel builds at it; the full
    /// check runs either way, and nothing is refused for want of a proof ([`HeldBody::prove`]).
    /// `None`: the router checks the record.
    fn check(&self, _faces: Option<&[u64]>, _rigor: Rigor) -> Option<Result<Validity, BackendError>> {
        None
    }

    /// Proves the faces the kernel built with [`Rigor::Fast`], `faces` of them by [`HeldTopology`]
    /// id or every one: what an export, a check of the body on request and a feature run again
    /// certified ask. Each face looked at, with its certainty after its proof
    /// ([`Certainty::Proved`], [`Certainty::Checked`], or [`Certainty::Unchecked`] when it
    /// cannot be proved: it is kept as built, never refused). Proving changes no geometry.
    /// `None`: the kernel builds nothing it has to prove.
    fn prove(&self, _faces: Option<&[u64]>) -> Option<Result<Vec<(u64, Certainty)>, BackendError>> {
        None
    }

    /// For each of `edges` (its [`HeldTopology`] ids, in order), whether its two faces meet
    /// within `angle` radians (in `(0, π/2)`) all along it, exactly: `Some(true)` a smooth join
    /// (a fillet's boundary, a plane tangent to a cylinder), `Some(false)` a crease somewhere along
    /// it (or a cusp, or an edge with other than two uses), `None` one the kernel leaves
    /// undecided, which is then not taken as smooth. A fillet or chamfer asks it of the edges
    /// picked, to refuse rounding a join with nothing to round. `None`: the router reads the
    /// record's.
    fn edges_within(&self, _edges: &[u64], _angle: f64) -> Option<Result<Vec<Option<bool>>, BackendError>> {
        None
    }

    /// How far `point` is from the body's faces, each by its [`HeldTopology`] id: the exact
    /// distance to the trimmed face (its rims included, never its display triangles), for every
    /// face within `reach` of it, and perhaps others past the reach, but always the nearest face.
    /// What finding the face a point lies on (a saved pick, a name's face) asks. `None`: the router
    /// measures the record's.
    fn face_distances(&self, _point: [f64; 3], _reach: f64) -> Option<Result<Vec<(u64, f64)>, BackendError>> {
        None
    }

    /// Certified contact between two bodies held by this kernel. They meet if they share
    /// material or their boundaries come within `tol`, a finite positive length.
    /// [`BackendError::ContactUndecided`] reports an undecided contact. `None` lets the router
    /// ask on the exchanged records.
    fn meets(&self, _other: &dyn HeldBody, _tol: f64) -> Option<Result<bool, BackendError>> {
        None
    }

    /// Whether this body and `other` (both this kernel's) share no interior volume, certified:
    /// `Some(true)` apart or touching flush with no overlap, `Some(false)` an overlap proved,
    /// `None` undecided. What an interference or clearance check asks of each pair of parts.
    /// `None` (the outer one): the router decides on the records, as for a body of another kernel.
    fn interiors_disjoint(&self, _other: &dyn HeldBody) -> Option<Result<Option<bool>, BackendError>> {
        None
    }

    /// Greatest depth that either body's boundary reaches inside the other body.
    /// Charge the search against `remaining` and name exhaustion in the answer.
    /// The outer `None` leaves the budget to the router to read the records.
    fn penetration(&self, _other: &dyn HeldBody, _tol: f64, _remaining: &mut usize) -> Option<Result<Penetration, BackendError>> {
        None
    }

    /// The point of the faces `faces`, or else of the edges `edges` (its [`HeldTopology`] ids; one
    /// list is empty), nearest `point`, on the exact trimmed faces or edges, and how far it is:
    /// `Ok(None)` when it finds none. What following a picked place on a face asks. `None`: the
    /// router measures the record's.
    fn closest_to_point(&self, _point: [f64; 3], _faces: &[u64], _edges: &[u64]) -> Option<Result<Option<([f64; 3], f64)>, BackendError>> {
        None
    }

    /// The tangent chain of `seeds` (its [`HeldTopology`] edge ids, each once): the seeds first,
    /// in order, then every other edge that continues one of them tangentially at a shared
    /// vertex (within `angles.join`), until no more do. An edge only one face uses ends a chain,
    /// and so do a seam and a smooth edge (within `angles.smooth`); a chain does not run on into
    /// an edge of the other convexity, nor (with `angles.stop_where_creases_close`) past a vertex
    /// where the crease of its two curved faces closes, nor into an edge of `passed_over` (one a
    /// pick passed over: a seam or a smooth join at a rim's vertex). What a fillet run along a
    /// chain asks. `None`: the router reads the record's.
    fn edge_chain(&self, _seeds: &[u64], _passed_over: &[u64], _angles: ChainAngles) -> Option<Result<Vec<u64>, BackendError>> {
        None
    }

    /// The body with the two faces either side of each of `edges` (its [`HeldTopology`] ids:
    /// edges between two faces of one shell on one plane) joined into one face, those edges and
    /// the vertices left on no other edge taken away, every other edge kept as it is. What a
    /// boolean or a shell asks after it splits a plane into faces it need not keep apart (the
    /// faces of one construction plane). Held by this kernel, with its history over `[self]`
    /// (each face from the faces it is made of). `Ok(None)` when it joins nothing (the edges
    /// cannot be told from the ones kept). `None`: the router merges the record's faces.
    fn merge_faces(&self, _edges: &[u64]) -> Option<Result<Option<std::sync::Arc<dyn HeldBody>>, BackendError>> {
        None
    }
}

/// A section of [`HeldKernel::closed_loft`]: edges of a body the kernel holds, picked by points on
/// them, or sketch curves.
pub type HeldClosedLoftSection<'a> = crate::op_values::ClosedLoftSection<'a, dyn HeldBody>;

/// A curve of [`HeldKernel::boundary_surface`], its edges those of a body the kernel holds.
pub type HeldBoundaryCurve<'a> = crate::op_values::BoundaryCurve<'a, dyn HeldBody>;

/// A solid a kernel made of faces ([`HeldKernel::sew_touching`]).
#[derive(Clone, Debug)]
pub struct HeldSewn {
    /// The solid.
    pub body: std::sync::Arc<dyn HeldBody>,
    /// For each face of the body, by its id, each once, the place among the faces given of the one
    /// it was made from. `None`: the kernel can't tell. Sheet metal then has no names for its faces,
    /// so a kernel that can tell should.
    pub from: Option<Vec<(u64, usize)>>,
}

/// Where a prism of [`HeldKernel::prism_to_next`] starts and ends, by the kernel's ids: neither a
/// slanted cap nor a leaning side shows by its angle which it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeldPrismEnds {
    /// The faces it starts from.
    pub start: Vec<u64>,
    /// The faces it ends in where no body stops it.
    pub far: Vec<u64>,
    /// The edges it ends in instead, where its leaning sides meet before the far end.
    pub tip: Vec<u64>,
}

/// A straight wall a kernel made ([`HeldKernel::straight_wall`]).
#[derive(Clone, Debug)]
pub struct HeldWall {
    /// The wall.
    pub wall: std::sync::Arc<dyn HeldBody>,
    /// What each of its faces is, by the kernel's ids, each face once.
    pub faces: Vec<(u64, cad_geom::plane_geom::WallFace)>,
    /// The edges its leaning sides meet in before the far end; none where they don't.
    pub tip: Vec<u64>,
}

impl HeldWall {
    /// Where the wall starts and ends.
    #[must_use]
    pub fn ends(&self) -> HeldPrismEnds {
        use cad_geom::plane_geom::WallFace;
        let all = |of: WallFace| self.faces.iter().filter(|(_, face)| *face == of).map(|(id, _)| *id).collect();
        HeldPrismEnds { start: all(WallFace::Start), far: all(WallFace::Far), tip: self.tip.clone() }
    }
}

/// What [`HeldKernel::prism_to_next`] found: [`crate::op_values::ToNextEnd`] with the kernel's body
/// in it. Bodies are named by their position in the bodies given, a face by the kernel's id of it on
/// the body named beside it.
#[derive(Clone, Debug)]
pub enum HeldToNextEnd {
    /// Every part of the profile ends at the first face it meets.
    Stopped {
        /// The kept solid; its history is over `[prism, bodies…]`, all the bodies given.
        body: std::sync::Arc<dyn HeldBody>,
        /// The bodies its ends lie on, least first.
        hit: Vec<usize>,
        /// The profile started inside the bodies' material, and runs to where it leaves it.
        inside: bool,
    },
    /// Part of the profile meets no body: `near` lies on the far end of that part.
    Missed { near: solidcore_record::Vec3 },
    /// Part of the profile runs on past the side of body `body`, beyond its face `face`, which faces
    /// away from the start somewhere.
    RunsOnPast { body: usize, face: u64 },
    /// Whether face `face` of body `body` faces the start all over is not proved.
    Unproved { body: usize, face: u64 },
    /// Part of the profile starts inside a body and part outside.
    Mixed,
    /// No body lies in the prism's way.
    NoBody,
}

/// A kernel whose bodies the router holds in their own form ([`HeldBody`]), object-safe, so the
/// composition root can hand the router a kernel whose types the router never names: the way a
/// kernel built outside this tree makes bodies. Each operation is optional: `None` has the router
/// run solidcore's, as for a kernel that does not take it.
pub trait HeldKernel: Send + Sync + std::fmt::Debug + 'static {
    /// The kernel's name, as the bodies it holds give it ([`HeldBody::backend`]).
    fn backend(&self) -> BackendId;

    /// The continuity orders this kernel builds exactly for `by`. A dialog offers these; an order
    /// outside them (a saved design's) the router hands to solidcore and counts, or refuses naming
    /// this kernel and the order. A kernel that says nothing builds up to tangent (G1).
    fn continuity_levels(&self, by: crate::Construction) -> crate::ContinuityLevels {
        crate::ContinuityLevels::default_for(by)
    }

    /// The kernel's version, as a bug or crash report records it beside its name
    /// (`docs/design/kernel-layer.md` §5). `None`: the report says "unknown".
    fn version(&self) -> Option<String> {
        None
    }

    /// A primitive solid, held by the kernel. `None`: the router builds solidcore's.
    fn primitive(&self, _p: &crate::Primitive) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// `a` with `b` by `op`, both bodies this kernel holds, held by it; `Ok(None)` when nothing
    /// is left. The result gives its history over `[a, b]` ([`HeldBody::history`], origins in
    /// the operands' own ids), which the router renumbers and checks. `None`: the router runs
    /// solidcore's boolean on the operands' records.
    fn boolean(
        &self,
        _a: &dyn HeldBody,
        _b: &dyn HeldBody,
        _op: crate::BoolOp,
    ) -> Option<Result<Option<std::sync::Arc<dyn HeldBody>>, BackendError>> {
        None
    }

    /// The union of `bodies` (two or more, all this kernel's) in one operation, held by this
    /// kernel, with its history over `bodies` in order, which the router renumbers and checks: a
    /// feature that unites many bodies at once (the copies of a pattern that meet, say) asks this
    /// instead of one boolean after another. `None`: the router runs solidcore's.
    fn union_all(&self, _bodies: &[&dyn HeldBody]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// Constant-radius rounds of the edges of `body` (a body this kernel holds) nearest `edges`,
    /// turning at side edges as `turn` says, held by this kernel, with its history over `[body]`.
    /// `None`: the router runs solidcore's.
    fn fillet(
        &self,
        _body: &dyn HeldBody,
        _edges: &[crate::Vec3],
        _radius: f64,
        _turn: crate::FilletTurn,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// [`HeldKernel::fillet`], with the picks whose edges are gone: where some rounds overflow
    /// their faces those are built first, and a picked edge one of them removes whole is not
    /// rounded; those picks come back with the body. `None`: the router runs solidcore's.
    fn fillet_removing(
        &self,
        _body: &dyn HeldBody,
        _edges: &[crate::Vec3],
        _radius: f64,
        _turn: crate::FilletTurn,
    ) -> Option<Result<(std::sync::Arc<dyn HeldBody>, Vec<crate::Vec3>), BackendError>> {
        None
    }

    /// Each edge of `body` nearest `edges` rounded at its own radius (`radii` in `edges`'
    /// order), in one blend, held by this kernel. `None`: the router runs solidcore's.
    fn fillet_each(
        &self,
        _body: &dyn HeldBody,
        _edges: &[crate::Vec3],
        _radii: &[f64],
        _turn: crate::FilletTurn,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A chamfer of the edges of `body` nearest `edges` with different setbacks on their two
    /// faces: `d1` along the first face (the one facing up most, the other with `flip`), the
    /// second as `side` says. `None`: the router runs solidcore's.
    fn chamfer_sides(
        &self,
        _body: &dyn HeldBody,
        _edges: &[crate::Vec3],
        _d1: f64,
        _side: crate::ChamferSide,
        _flip: bool,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A thread's end chamfered on `body` ([`crate::EndChamfer`]), held by this kernel. `None`:
    /// the router runs solidcore's.
    fn chamfer_end(&self, _body: &dyn HeldBody, _end: &crate::EndChamfer) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A round of the edge of `body` nearest `edge_at` whose radius follows `law` from the end
    /// nearest `start`, held by this kernel, with its history over `[body]`. One end's radius
    /// may be zero. `None`: the router runs solidcore's.
    fn fillet_variable(
        &self,
        _body: &dyn HeldBody,
        _edge_at: crate::Vec3,
        _start: crate::Vec3,
        _law: &crate::op_values::RadiusSpline,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// [`HeldKernel::fillet_variable`] along the tangent chain of edges nearest `edges`: `law`
    /// runs over the whole chain from its end nearest `start`, each edge taking the part its
    /// share of the chain's length gives. `None`: the router runs solidcore's.
    fn fillet_variable_chain(
        &self,
        _body: &dyn HeldBody,
        _edges: &[crate::Vec3],
        _start: crate::Vec3,
        _law: &crate::op_values::RadiusSpline,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// Several tangent chains of `body` rounded together, each of `chains` as
    /// [`HeldKernel::fillet_variable_chain`] rounds one. `None`: the router runs solidcore's.
    fn fillet_variable_chains(
        &self,
        _body: &dyn HeldBody,
        _chains: &[Vec<crate::Vec3>],
        _start: crate::Vec3,
        _law: &crate::op_values::RadiusSpline,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A constant round of the edges of `body` nearest `edges` at `radius`; where that is too
    /// large, each edge it does not fit on alone tapered to the room along it. The result held by
    /// this kernel, with its history over `[body]`, and the taper of each edge in `edges`' order
    /// (`None` where the radius stays constant). `None`: the router runs solidcore's.
    #[allow(clippy::type_complexity)]
    fn fillet_tapered(
        &self,
        _body: &dyn HeldBody,
        _edges: &[crate::Vec3],
        _radius: f64,
    ) -> Option<Result<(std::sync::Arc<dyn HeldBody>, Vec<Option<crate::op_values::Taper>>), BackendError>> {
        None
    }

    /// Rounds of the edges of `body` nearest `edges` that are `chord` wide across, contact to
    /// contact, their radius following the face angle along each edge; held by this kernel, with
    /// its history over `[body]`; with it the picks whose edges are gone, as
    /// [`HeldKernel::fillet_removing`] gives them. `None`: the router runs solidcore's.
    #[allow(clippy::type_complexity)]
    fn fillet_chord(
        &self,
        _body: &dyn HeldBody,
        _edges: &[crate::Vec3],
        _chord: f64,
    ) -> Option<Result<(std::sync::Arc<dyn HeldBody>, Vec<crate::Vec3>), BackendError>> {
        None
    }

    /// Curvature-continuous (G2) rounds of the edges of `body` nearest `edges` at `radius`, held
    /// by this kernel, with its history over `[body]`. `None`: the router runs solidcore's.
    fn fillet_g2(&self, _body: &dyn HeldBody, _edges: &[crate::Vec3], _radius: f64) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// Rounds of the edges of `body` nearest `edges` at `radius` whose corners, where three or
    /// more rounded edges meet, are curvature-continuous patches set back from the vertices
    /// nearest each point of `setbacks` by its distance; the rounds' own sections circular, or
    /// curvature-continuous too with `curvature`. Held by this kernel, with its history over
    /// `[body]`; with it the picks whose edges are gone, as [`HeldKernel::fillet_removing`]
    /// gives them. `None`: the router runs solidcore's.
    #[allow(clippy::type_complexity)]
    fn fillet_g2_corners(
        &self,
        _body: &dyn HeldBody,
        _edges: &[crate::Vec3],
        _radius: f64,
        _setbacks: &[(crate::Vec3, f64)],
        _curvature: bool,
    ) -> Option<Result<(std::sync::Arc<dyn HeldBody>, Vec<crate::Vec3>), BackendError>> {
        None
    }

    /// Rounds of the edges of `body` nearest `edges` that leave the two faces at the two
    /// `distances` from the edge (`flip` swaps which face takes which), held by this kernel, with
    /// its history over `[body]`. `None`: the router runs solidcore's.
    fn fillet_two_distances(
        &self,
        _body: &dyn HeldBody,
        _edges: &[crate::Vec3],
        _distances: [f64; 2],
        _flip: bool,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// Rounds of the edges of `body` nearest each point of `edges`, each at its own radius, in
    /// one blend with mitred corners; held by this kernel, with its history over `[body]`. `None`:
    /// the router runs solidcore's.
    fn fillet_radii(&self, _body: &dyn HeldBody, _edges: &[(crate::Vec3, f64)]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The corners of `body` at the vertices nearest `vertices` cut off, the cut meeting the
    /// vertex's three edges at `distances` along them; held by this kernel, with its history over
    /// `[body]`. `None`: the router runs solidcore's.
    fn chamfer_vertices(
        &self,
        _body: &dyn HeldBody,
        _vertices: &[crate::Vec3],
        _distances: [f64; 3],
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The band of the planar face of `body` at `at` that runs `width` wide along the face's outer
    /// loop (`outside`) or its inner loop raised by `height` along the face's outward normal (a
    /// plastic part's lip): the band's walls continue the walls below, the rest of the face stays.
    /// Held by this kernel, with its history over `[body]`, and checked as solidcore's band is (a
    /// band that is not a valid solid is refused). An error, refusals included, is logged and the
    /// band is built from solidcore's form of the body, which refuses in its own words; so does
    /// `None`.
    fn raise_band(
        &self,
        _body: &dyn HeldBody,
        _at: crate::Vec3,
        _width: f64,
        _height: f64,
        _outside: bool,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A surface body of the open or closed `chains` on `plane` extruded from `start` to `end`
    /// along its normal, held by this kernel, with its history over no operands. `None`: the
    /// router runs solidcore's.
    fn extrude_sheet(
        &self,
        _plane: &crate::Plane,
        _chains: &[Vec<crate::Seg2>],
        _start: f64,
        _end: f64,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A surface body of `chains` on `plane` turned about `axis` (plane coordinates) from
    /// `start` through `sweep` (radians); `faced` closes the turn's ends on a full turn's seam as
    /// faces the way the solid revolve does, else as the older sheets did. Held by this kernel,
    /// with its history over no operands. `None`: the router runs solidcore's.
    #[allow(clippy::too_many_arguments)]
    fn revolve_sheet(
        &self,
        _plane: &crate::Plane,
        _chains: &[Vec<crate::Seg2>],
        _axis: crate::Axis2,
        _start: f64,
        _sweep: f64,
        _faced: bool,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A surface body of `chains` on `plane` swept along `path` with `options`, held by this
    /// kernel, with its history over no operands. `None`: the router runs solidcore's.
    fn sweep_sheet(
        &self,
        _plane: &crate::Plane,
        _chains: &[Vec<crate::Seg2>],
        _path: &[crate::PathSpan],
        _options: &crate::SweepOptions,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A surface body lofted through the open or closed curve `sections` (each on its plane),
    /// along the guide `rails` fitted as `fit` says; held by this kernel, with its history over
    /// no operands. `None`: the router runs solidcore's.
    fn loft_sheet(
        &self,
        _sections: &[(crate::Plane, Vec<crate::Seg2>)],
        _rails: &[Vec<crate::Vec3>],
        _fit: crate::RailFit,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// `body`'s faces as a surface body (a closed solid a closed surface, no shell bounding a
    /// region), held by this kernel, with its history over `[body]` (each face and edge the
    /// body's). `None`: the router runs solidcore's.
    fn as_surface(&self, _body: &dyn HeldBody) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The faces of `body` at the points `at` copied out as a surface body, held by this kernel,
    /// with its history over `[body]` (each face and edge the body's). `None`: the router runs
    /// solidcore's.
    fn copy_faces(&self, _body: &dyn HeldBody, _at: &[crate::Vec3]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A one-face planar surface whose straight edges at the points `at` move outward in its
    /// plane by `distance`, their neighbours lengthened to meet them; held by this kernel, with its
    /// history over `[body]`. `None`: the router runs solidcore's.
    fn extend_edges(&self, _body: &dyn HeldBody, _at: &[crate::Vec3], _distance: f64) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A surface filling the closed loop of the edges of `body` at the points `at`, on the body's
    /// own edges; held by this kernel, with its history over `[body]`. `None`: the router runs
    /// solidcore's.
    fn patch_edges(&self, _body: &dyn HeldBody, _at: &[crate::Vec3]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A sheet filling the closed loop of the edges of `body` at the points `at`, on the body's own
    /// edges, as `spec` asks: how it meets the face beside each edge, the points it passes through,
    /// how full it is. The sheet alone, without the body's faces, and what the fill achieved. Held by
    /// this kernel, with its history over `[body]`. `None`: the router runs solidcore's.
    fn patch_edges_with(
        &self,
        _body: &dyn HeldBody,
        _at: &[crate::Vec3],
        _spec: &crate::op_values::PatchSpec,
    ) -> Option<Result<(std::sync::Arc<dyn HeldBody>, crate::op_values::PatchReport), BackendError>> {
        None
    }

    /// `body` with the faces `faces` (this kernel's ids) taken away and the gap left open, held
    /// by this kernel, with its history over `[body]`. `None`: the router runs solidcore's.
    fn remove_faces(&self, _body: &dyn HeldBody, _faces: &[u64]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A surface body with the faces at the points `at` (every face when none) turned over, held
    /// by this kernel, with its history over `[body]`. `None`: the router runs solidcore's.
    fn reverse_faces(&self, _body: &dyn HeldBody, _at: &[crate::Vec3]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The faces of `body` taken apart: each face at a point of `at` (every face when none) a
    /// surface body of its own, and the faces left, if any, one more; each held by this kernel,
    /// with its history over `[body]`. `None`: the router runs solidcore's.
    #[allow(clippy::type_complexity)]
    fn unstitch(
        &self,
        _body: &dyn HeldBody,
        _at: &[crate::Vec3],
    ) -> Option<Result<(Vec<std::sync::Arc<dyn HeldBody>>, Option<std::sync::Arc<dyn HeldBody>>), BackendError>> {
        None
    }

    /// `bodies` (all this kernel's) sewn along edges that coincide within `tol` (the kernel's
    /// working tolerance when not positive), an edge split where another body's vertex lies on it:
    /// one body, a solid when the faces close up, held by this kernel, with its history over
    /// `bodies`. `None`: the router runs solidcore's.
    fn stitch(&self, _bodies: &[&dyn HeldBody], _tol: f64) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// `bodies` (two or more, all this kernel's, each apart from the others: no two meet or
    /// touch) as one body of several pieces, nothing merged or cut: every face is a face of one
    /// of them, as it was. Held by this kernel, with its history over `bodies` (each face from
    /// the face of the piece it is). A pattern of separate copies or a grid of cells is joined
    /// this way. `None`: the router runs solidcore's.
    fn join_pieces(&self, _bodies: &[&dyn HeldBody]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// Constant-radius rounds of the edges of `body` nearest `edges`, set back from the corners at
    /// the vertices nearest each point of `setbacks` by its distance, with a patch between the
    /// rounds there; held by this kernel. `None`: the router runs solidcore's.
    fn fillet_setback(
        &self,
        _body: &dyn HeldBody,
        _edges: &[crate::Vec3],
        _radius: f64,
        _setbacks: &[(crate::Vec3, f64)],
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// [`HeldKernel::chamfer`], and where a single concave chamfer runs off the flat face it rolls
    /// on, that face carried on. `None`: the router runs solidcore's.
    fn chamfer_carrying_face(
        &self,
        _body: &dyn HeldBody,
        _edges: &[crate::Vec3],
        _distance: f64,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// [`HeldKernel::chamfer_sides`], carrying a flat face on as
    /// [`HeldKernel::chamfer_carrying_face`]. `None`: the router runs solidcore's.
    fn chamfer_sides_carrying_face(
        &self,
        _body: &dyn HeldBody,
        _edges: &[crate::Vec3],
        _d1: f64,
        _side: crate::ChamferSide,
        _first: crate::FirstFace,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// An equal chamfer of the edges of `body` (a body this kernel holds) nearest `edges`, held by
    /// this kernel, with its history over `[body]`. `None`: the router runs solidcore's.
    fn chamfer(&self, _body: &dyn HeldBody, _edges: &[crate::Vec3], _distance: f64) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// `body` (a body this kernel holds) hollowed to `thickness`, open at the faces nearest
    /// `open`, held by this kernel, with its history over `[body]`. `None`: the router runs
    /// solidcore's.
    fn shell(&self, _body: &dyn HeldBody, _open: &[crate::Vec3], _thickness: f64) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A sheet `body` (a body this kernel holds) thickened to `thickness`, to one side or both
    /// (`symmetric`), held by this kernel with its history over `[body]`. `None`: the router runs
    /// solidcore's.
    fn thicken(&self, _body: &dyn HeldBody, _thickness: f64, _symmetric: bool) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A tool grown for a cut's clearance: the faces of the closed solid `body` (every face, or
    /// the faces nearest the points `faces`) moved `distance` along their outward normals
    /// (negative: in), the faces around them extended or trimmed to meet them; with `round`,
    /// each edge the move opens rounded with that radius. Held by this kernel, with its history
    /// over `[body]`. `None`: the router runs solidcore's.
    fn offset_tool(
        &self,
        _body: &dyn HeldBody,
        _faces: Option<&[crate::Vec3]>,
        _distance: f64,
        _round: Option<f64>,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// Face `face` of `body` (an id in its topology) untrimmed: the inner loops `holes` names
    /// taken away and, with `outer`, its outer boundary restored to its surface's natural bounds
    /// (an analytic surface's: the face's own span), the restored boundary along the surface's
    /// parameter lines. A surface body: the untrimmed face on its own, or, with `in_place` and a
    /// surface `body`, the body with that face untrimmed (a solid's face is always copied out).
    /// Held by this kernel, with its history over `[body]` (the untrimmed face is the face it
    /// came from, trimmed differently). `None`: the router runs solidcore's.
    fn untrim(
        &self,
        _body: &dyn HeldBody,
        _face: u64,
        _holes: crate::UntrimHoles<'_>,
        _outer: bool,
        _in_place: bool,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The faces `faces` of `body` (ids in its topology) copied out as one surface body, each
    /// onto its surface's offset by `distance` along its outward normal; a distance of zero copies
    /// the faces. Sewn only along edges the faces share in `body`, where the two offsets of that
    /// edge lie within `tolerance` (neighbours meeting smoothly stay joined; across a sharp edge
    /// they come apart). Faces or edges that only come to lie on each other are not sewn: they are
    /// left apart, or the offset is refused by a kernel that can't hold them so. The caller must
    /// take either. Held by this kernel, with its history over `[body]` (each face the offset of
    /// the face it came from). `None`: the router runs solidcore's.
    fn offset_surface(
        &self,
        _body: &dyn HeldBody,
        _faces: &[u64],
        _distance: f64,
        _tolerance: f64,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The faces of `body` nearest `at` moved `distance` along their normals, held by this kernel
    /// with its history over `[body]`. `None`: the router runs solidcore's.
    fn offset_faces(&self, _body: &dyn HeldBody, _at: &[crate::Vec3], _distance: f64) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The face of `body` nearest `at` with its support turned by `angle` (radians) about the
    /// axis through `origin` along `axis`, then moved by `translate`; the faces round it stay on
    /// their own supports. Held by this kernel with its history over `[body]`. `None`: the
    /// router runs solidcore's.
    #[allow(clippy::too_many_arguments)]
    fn transform_face(
        &self,
        _body: &dyn HeldBody,
        _at: crate::Vec3,
        _translate: crate::Vec3,
        _origin: crate::Vec3,
        _axis: crate::Vec3,
        _angle: f64,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The faces of `body` nearest `faces` tilted by `angle` (radians) about their line on the
    /// `neutral` plane, leaning in going along `pull`. Held by this kernel with its history over
    /// `[body]`. `None`: the router runs solidcore's.
    fn draft(
        &self,
        _body: &dyn HeldBody,
        _faces: &[crate::Vec3],
        _neutral: &crate::Plane,
        _pull: crate::Vec3,
        _angle: f64,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// `region` on `plane` swept along `path` as `options` say, held by this kernel, with its
    /// history over no operands (the faces swept from the profile's segments, the caps).
    /// `None`: the router runs solidcore's.
    fn sweep(
        &self,
        _plane: &crate::Plane,
        _region: &crate::Region2,
        _path: &[crate::PathSpan],
        _options: &crate::SweepOptions,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// `region` on `plane` swept along `helix`, held by this kernel, with its history over no
    /// operands. `None`: the router runs solidcore's.
    fn sweep_helix(
        &self,
        _plane: &crate::Plane,
        _region: &crate::Region2,
        _helix: &crate::Helix<'_>,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// `region` on `plane` swept along `path`, a path through 3D sketch curves (each spline
    /// exactly, each polyline as its lines), as `options` say, held by this kernel, with its
    /// history over no operands. `None`: the router runs solidcore's.
    fn sweep_points(
        &self,
        _plane: &crate::Plane,
        _region: &crate::Region2,
        _path: &crate::PointPath,
        _options: &crate::SweepOptions,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// Whether the material of `parts`, bodies this kernel holds placed in one frame, is its own
    /// mirror image in the plane through `origin` square to `normal`, decided on their faces and
    /// edges ([`crate::Modelling::mirror_symmetric`]). `None`: the router asks solidcore.
    fn mirror_symmetric(&self, _parts: &[&dyn HeldBody], _origin: crate::Vec3, _normal: crate::Vec3) -> Option<Result<bool, BackendError>> {
        None
    }

    /// A loft through closed planar `sections` with holes (each a region on its plane), held by
    /// this kernel, with its history over no operands. `None`: the router runs solidcore's.
    fn loft_regions(&self, _sections: &[(crate::Plane, crate::Region2)]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A loft from the loop `section` on `plane` to `apex` off it, guided by `rails` fitted as
    /// `fit`, held by this kernel, with its history over no operands. `None`: the router runs
    /// solidcore's.
    fn loft_to_point(
        &self,
        _plane: &crate::Plane,
        _section: &crate::Loop2,
        _apex: crate::Vec3,
        _rails: &[Vec<crate::Vec3>],
        _fit: crate::RailFit,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// [`HeldKernel::loft_to_point`] closing in a dome: the walls reach `apex` tangent to the
    /// plane through it parallel to the section's. `None`: the router runs solidcore's.
    fn loft_to_point_tangent(
        &self,
        _plane: &crate::Plane,
        _section: &crate::Loop2,
        _apex: crate::Vec3,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A loft through two or more closed planar `sections`, in order, closing at `apex` past the
    /// last, following guide `rails` if any, held by this kernel, with its history over no
    /// operands. `None`: the router runs solidcore's (#15860).
    fn loft_sections_to_point(
        &self,
        _sections: &[(crate::Plane, crate::Loop2)],
        _joins: &[bool],
        _apex: crate::Vec3,
        _rails: &[Vec<crate::Vec3>],
        _fit: crate::RailFit,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A loft through `sections` (each a loop on its plane), guided by `rails` fitted as `fit`
    /// says, held by this kernel, with its history over no operands. `None`: the router runs
    /// solidcore's.
    fn loft(
        &self,
        _sections: &[(crate::Plane, crate::Loop2)],
        _rails: &[Vec<crate::Vec3>],
        _fit: crate::RailFit,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A loft through the closed planar `sections`, in order, that follows `centerline`: a chain
    /// of curves meeting tangent that crosses the plane of every section once.
    /// `homogeneous_spacing` as [`crate::op_values::LoftShape::homogeneous_spacing`]. Held by this
    /// kernel, with its history over no operands: each wall the section segments it runs between
    /// (numbered through the sections in order), and the two caps, which the router takes off for
    /// the loft as a surface. `None`: the router runs solidcore's.
    fn loft_along_centerline(
        &self,
        _sections: &[(crate::Plane, crate::Loop2)],
        _centerline: &[crate::PathSpan],
        _homogeneous_spacing: bool,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// [`HeldKernel::loft`] whose shape is set. `joins` has one entry a segment, through the
    /// sections in order: whether it comes from the same drawn curve as the segment before it (a
    /// loop's first segment as its last), so that the pieces of one curve are lofted as one.
    /// `shape` pairs points of the sections, and says how the loft leaves its ends and how its
    /// sections are spaced. A rail runs from the first section to the last and passes every one
    /// within 1e-4 of the diagonal of the sections' box (1e-6 at least). An error where this
    /// kernel can't build the loft asked for (connectors beside three rails, say); `None` only
    /// where it doesn't follow a setting that keeps an older design's shape
    /// (`homogeneous_spacing`, `control_point_ends`, [`crate::RailFit::LeaningWarp`]) or takes no
    /// such lofts at all: the router runs solidcore's. A setting this kernel doesn't follow is never
    /// ignored: it gives an error or `None`.
    fn loft_shaped(
        &self,
        _sections: &[(crate::Plane, crate::Loop2)],
        _joins: &[bool],
        _rails: &[Vec<crate::Vec3>],
        _fit: crate::RailFit,
        _shape: &crate::op_values::LoftShape,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// [`HeldKernel::loft_regions`] whose shape is set, `joins` and `shape` as in
    /// [`HeldKernel::loft_shaped`], the segments of a region numbered outer loop then holes.
    /// An error where this kernel can't build the loft asked for, `None` as
    /// [`HeldKernel::loft_shaped`] says; a setting it doesn't follow is never ignored: it gives an
    /// error or `None`.
    fn loft_regions_shaped(
        &self,
        _sections: &[(crate::Plane, crate::Region2)],
        _joins: &[bool],
        _shape: &crate::op_values::LoftShape,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// [`HeldKernel::loft_sheet`] whose shape is set: `joins` has a list for each section, as
    /// [`HeldKernel::loft_shaped`] reads its own. `faced`: the walls face out of the region closed
    /// sections bound, and along an open section's direction crossed with its plane's normal; off,
    /// each along its surface's own normal, as designs saved before `faced` have it.
    /// An error where this kernel can't build the loft asked for, `None` as
    /// [`HeldKernel::loft_shaped`] says; a setting it doesn't follow is never ignored: it gives an
    /// error or `None`.
    fn loft_sheet_shaped(
        &self,
        _sections: &[(crate::Plane, Vec<crate::Seg2>)],
        _joins: &[Vec<bool>],
        _rails: &[Vec<crate::Vec3>],
        _fit: crate::RailFit,
        _faced: bool,
        _shape: &crate::op_values::LoftShape,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// [`HeldKernel::loft_sheet_shaped`] without rails, whose ends meet the straight extrusion of
    /// their section square to its plane, each with the continuity `shape` gives it (one at least
    /// is above G0). `crown` (-0.9 to 3) says how fast each end leaves: 0 at the speed of the
    /// straight way to the next section. Of `shape` only `continuity`, `homogeneous_spacing`,
    /// `control_point_ends` and `steady_halves` count here: the rest is as by default.
    /// An error where this kernel can't build the loft asked for, `None` as
    /// [`HeldKernel::loft_shaped`] says; a setting it doesn't follow is never ignored: it gives an
    /// error or `None`.
    fn loft_sheet_square_ends(
        &self,
        _sections: &[(crate::Plane, Vec<crate::Seg2>)],
        _joins: &[Vec<bool>],
        _faced: bool,
        _crown: [f64; 2],
        _shape: &crate::op_values::LoftShape,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The surface through two closed planar `sections` that leaves section `tangent_at` (0 or 1)
    /// along the line between the two sections' centres, `crown` (-0.9 to 3) saying how fast (0 at
    /// the speed of the straight way), and passes through the other as it comes. `faced` as in
    /// [`HeldKernel::loft_sheet_shaped`]. Held by this kernel, with its history over no operands
    /// (each wall the section segments it runs between). `None`: the router runs solidcore's.
    fn loft_sheet_planar_g1(
        &self,
        _sections: &[(crate::Plane, Vec<crate::Seg2>); 2],
        _tangent_at: usize,
        _crown: f64,
        _faced: bool,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// [`HeldKernel::loft_sheet_shaped`] through sections that need not be planar, along rails or
    /// paired by connectors (`guides`). A section in space is one curve for each piece of its path,
    /// whatever `joins` says of it. `homogeneous_spacing` and `steady_halves` as in
    /// [`crate::op_values::LoftShape`].
    /// An error where this kernel can't build the loft asked for, `None` as
    /// [`HeldKernel::loft_shaped`] says; a setting it doesn't follow is never ignored: it gives an
    /// error or `None`.
    fn loft_sheet_space(
        &self,
        _sections: &[crate::op_values::SpaceLoftSection],
        _joins: &[Vec<bool>],
        _guides: crate::op_values::SpaceLoftGuides<'_>,
        _faced: bool,
        _homogeneous_spacing: bool,
        _steady_halves: bool,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A surface through cross-sections given by their stations: `strips[j][i]` is section `i` of
    /// strip `j`, `samples` stations each, the strips side by side along the sections and sewn into
    /// one surface (a plain blend is one strip, of one face). `orders` is what the surface repeats
    /// of the frames at the first and the last section, `crown` (-0.9 to 3) how fast it leaves
    /// each. Held by this kernel, without a history: stations name nothing the faces could come
    /// from. `None`: the router runs solidcore's.
    fn loft_blend(
        &self,
        _strips: &[Vec<Vec<crate::op_values::Frame>>],
        _orders: [crate::Continuity; 2],
        _crown: [f64; 2],
        _samples: usize,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A surface through closed `sections`, in order, one of them at least a chain of edges of a
    /// body this kernel holds, and whether a section has a corner. The way a section is drawn round
    /// and where it starts make no difference. `orders` is what the surface repeats at the first and
    /// the last section of the face behind the picked edges, continued out over them (sketch curves
    /// have no face: they are left straight towards the middle of the next section), `crown` (-0.9
    /// to 3) how fast it leaves each. `samples` is the least number of stations to
    /// read along a section: a kernel may take more, or loft the sections' own curves, and may give
    /// the surface as one face or as several. Held by this kernel, without a history. `None`:
    /// the router runs solidcore's.
    fn closed_loft(
        &self,
        _sections: &[HeldClosedLoftSection<'_>],
        _orders: [crate::Continuity; 2],
        _crown: [f64; 2],
        _samples: usize,
    ) -> Option<Result<(std::sync::Arc<dyn HeldBody>, bool), BackendError>> {
        None
    }

    /// The lofted sheet `body` (one this kernel holds) kept between two of the `sections` it runs
    /// through, `keep` their indices: each wall cut back to the lines of it those sections lie
    /// along. Held by this kernel, with its history over `[body]` (each wall the one it is part
    /// of), which the router carries back to what `body` was made from. `None`: the router runs
    /// solidcore's.
    fn loft_sheet_relimited(
        &self,
        _body: &dyn HeldBody,
        _sections: &[crate::op_values::SpaceLoftSection],
        _keep: [usize; 2],
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The solid `prism`, run along `along`, cut where each part of it first meets the material of
    /// `bodies`, or leaves it where it starts inside. `ends` says where the prism starts and ends.
    /// Without `ends` its caps are square to `along`, and the kernel tells them by that; a slanted or
    /// leaning prism always names its ends. With `keep_inside`, of a profile that starts partly inside
    /// the material the inside part is kept (the tool of a cut); else that is
    /// [`HeldToNextEnd::Mixed`]. `bodies` may be empty ([`HeldToNextEnd::NoBody`]) or hold some that
    /// are nowhere near the prism. All bodies are ones this kernel holds. `None`: the router runs
    /// solidcore's.
    fn prism_to_next(
        &self,
        _prism: &dyn HeldBody,
        _ends: Option<&HeldPrismEnds>,
        _bodies: &[&dyn HeldBody],
        _along: solidcore_record::Vec3,
        _keep_inside: bool,
    ) -> Option<Result<HeldToNextEnd, BackendError>> {
        None
    }

    /// The solid `wall` describes, run on by `travel`, and `thickness` across, half to each side.
    /// With `draft` (pull, angle) its two long sides lean about the plane `DirectedWall::draft_plane`
    /// gives: square to the pull, through the middle of the wall's line or through the point the wall
    /// has its thickness at, as [`HeldKernel::draft`] leans faces. The start may be oblique to the
    /// travel. Leaning sides may meet before the far end: they close the wall in an edge, and it has
    /// no `Far` face. Sides that already meet on the start are an error. Held by this kernel, without
    /// a history: [`HeldWall`] says what each face is. `None`: the router runs solidcore's.
    fn straight_wall(
        &self,
        _wall: &cad_geom::plane_geom::DirectedWall,
        _travel: f64,
        _thickness: f64,
        _draft: Option<(solidcore_record::Vec3, f64)>,
    ) -> Option<Result<HeldWall, BackendError>> {
        None
    }

    /// The surface `walls`, swept along `along`, cut where it first runs into `bodies`, each body's
    /// faces as they are and never extended. The walls start in one plane square to `along`, and each
    /// point of `starts` lies in it, a corner of one chain of walls: the pieces kept are those joined
    /// to these. A piece that would run on past the side of a body is an error. Held by this kernel,
    /// with its history over `[walls]`; `Ok(None)`: no body cuts the walls. `None`: the router runs
    /// solidcore's.
    fn stop_at_bodies(
        &self,
        _walls: &dyn HeldBody,
        _bodies: &[&dyn HeldBody],
        _starts: &[solidcore_record::Vec3],
        _along: solidcore_record::Vec3,
    ) -> Option<Result<Option<std::sync::Arc<dyn HeldBody>>, BackendError>> {
        None
    }

    /// `tool`, a prism run on past `face` of `target`, cut at that face's surface, carried on past the
    /// face's edges, where it crosses it as it does at `near`, a point of the face. Keeps the pieces
    /// that start at height `start` along `plane`'s normal; `far` is the height of the prism's other
    /// end. Each piece held by this kernel, with its history over `[tool]`, the cut face new.
    /// `Ok(None)`: the profile doesn't lie wholly on the face. `None`: the router runs solidcore's.
    #[allow(clippy::too_many_arguments)]
    fn face_split_if_on_face(
        &self,
        _tool: &dyn HeldBody,
        _target: &dyn HeldBody,
        _face: u64,
        _near: solidcore_record::Vec3,
        _plane: &crate::Plane,
        _start: f64,
        _far: f64,
    ) -> Option<Result<Option<Vec<std::sync::Arc<dyn HeldBody>>>, BackendError>> {
        None
    }

    /// The flat surface filling `region` on `plane`, its normal along the plane's. The numbers of
    /// its edges are saved in designs, and they come from the order in which the kernel's topology
    /// lists them. So the face lists its outer loop first and then the holes in the region's
    /// order; seen from the side the plane's normal points to, the outer loop runs counter-clockwise
    /// and the holes clockwise. Each loop has one edge for each segment and starts with the region's
    /// first; a loop drawn the other way round is turned over, so it starts with its last. The
    /// shell uses the face forward. Held by this kernel, with its history over no operands: the
    /// face is new. `None`: the router runs solidcore's.
    fn patch_region(&self, _plane: &crate::Plane, _region: &crate::Region2) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The surface filling the closed `path` of curves in space, its edges those curves, one for
    /// each piece. `crown` (-0.9 to 3) fills its middle; a path that lies in a plane gives the
    /// plane, whatever the crown. Held by this kernel, without a history. `None`: the router runs
    /// solidcore's.
    fn patch_path(&self, _path: &crate::PointPath, _crown: f64) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The one-face `sheet` raised to a dome over its loop: `crown` (-0.9 to 3) times the loop's
    /// diagonal high, along the plane's normal whose largest component is positive. It keeps the
    /// plane along the loop to the highest of `orders`, at least the tangent plane and at most G3;
    /// the app asks for no more. A kernel that can't keep the order asked for refuses. The dome keeps
    /// the sheet's edges and the side it faces. The router doesn't ask for a crown of 0, which is the
    /// sheet itself. Held by this kernel, with its history over `[sheet]`: the face is new, each edge
    /// comes from the sheet's. `None`: the router runs solidcore's.
    fn crown_loop_sheet(
        &self,
        _sheet: &dyn HeldBody,
        _crown: f64,
        _orders: &[crate::Continuity],
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// One face joining two `boundaries`, each with `samples` stations and the order it repeats of
    /// the surface beside it (G0 to G3). `crown` (-0.9 to 3) shapes only the middle. The face meets
    /// the boundaries at the stations; on a curved boundary it can miss them in between, so it isn't
    /// promised to close with a neighbour. Held by this kernel, without a history. `None`: the router
    /// runs solidcore's.
    fn boundary_patch(
        &self,
        _boundaries: &[crate::op_values::Boundary],
        _crown: f64,
        _samples: usize,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// One face through the curves `u`, crossed by the curves `v` (none: through `u` alone), with
    /// what is worth telling of it. Each pick of a body's edges takes the whole edge the user sees,
    /// also where a seam cuts it into pieces. Where the whole edges close on themselves (a full rim
    /// picked for part of it) or do not form a chain, only the pieces picked are taken. Along a
    /// [`crate::op_values::CurveSource::Mirrored`] curve the face leaves the mirror plane square; a
    /// kernel that can't do that answers `None`, never with a face that leaves it otherwise. A curve's
    /// `label` is its name for messages, and the notes name it by that. No notes doesn't mean that
    /// there is nothing to tell: a kernel may not look for it. Held by this kernel, with its history
    /// over no operands: the face and its edges are new. `None`: the router runs solidcore's.
    #[allow(clippy::type_complexity)]
    fn boundary_surface(
        &self,
        _u: &[HeldBoundaryCurve<'_>],
        _v: &[HeldBoundaryCurve<'_>],
    ) -> Option<Result<(std::sync::Arc<dyn HeldBody>, Vec<crate::op_values::BoundaryNote>), BackendError>> {
        None
    }

    /// The closed solid with the faces `faces`, which may touch itself. Where four faces meet along a
    /// straight edge, they are listed as [`HeldTopology`] says. Where faces meet at a point in groups
    /// that share no edge, each group gets a vertex of its own. A face whose loops meet at a vertex has
    /// them as one loop through it. Held by this kernel, without a history: [`HeldSewn::from`] says
    /// what its faces were made from. `None`: the router runs solidcore's.
    fn sew_touching(&self, _faces: &[crate::op_values::FaceSpec]) -> Option<Result<HeldSewn, BackendError>> {
        None
    }

    /// `regions` on `plane` extruded from `start` to `end` along its normal, side faces as
    /// `sides` says: one body per region that stays apart, in the regions' order, each held by
    /// this kernel with its history over no operands (the side faces swept from the profile's
    /// segments, numbered outer loop then holes, the caps), which the router names the faces'
    /// construction sources by. `None`: the router runs solidcore's.
    fn extrude(
        &self,
        _plane: &crate::Plane,
        _regions: &[crate::Region2],
        _start: f64,
        _end: f64,
        _sides: crate::ExtrudeSides<'_>,
    ) -> Option<Result<Vec<std::sync::Arc<dyn HeldBody>>, BackendError>> {
        None
    }

    /// The material of `regions` on `plane` (overlapping ones merged) extruded from `start` to
    /// `end` along its normal, as one body held by this kernel, with its history over no
    /// operands. `None`: the router runs solidcore's.
    fn extrude_material(
        &self,
        _plane: &crate::Plane,
        _regions: &[crate::Region2],
        _start: f64,
        _end: f64,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// One region on `plane` extruded with sloping sides as `taper` says, held by this kernel,
    /// with its history over no operands. `None`: the router runs solidcore's.
    fn extrude_tapered(
        &self,
        _plane: &crate::Plane,
        _region: &crate::Region2,
        _taper: &crate::Taper,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// `regions` on `plane` turned by `angle` (radians) about `axis` (plane coordinates), faces
    /// as `sides` says; `whole` asks for the whole revolution's form where the angle is a full
    /// turn. One body per region that stays apart, in the regions' order, each held by this
    /// kernel with its history over no operands. `None`: the router runs solidcore's.
    #[allow(clippy::too_many_arguments)]
    fn revolve(
        &self,
        _plane: &crate::Plane,
        _regions: &[crate::Region2],
        _axis: crate::Axis2,
        _angle: f64,
        _whole: bool,
        _sides: crate::RevolveSides<'_>,
    ) -> Option<Result<Vec<std::sync::Arc<dyn HeldBody>>, BackendError>> {
        None
    }

    /// The faces `faces` (ids in `body`'s [`HeldBody::topology`]) of `body` (a body this kernel
    /// holds) split where `tool` meets them; the solid is unchanged. Held by this kernel, with
    /// its history over `[body]`: each piece of a split face Split from it, every other face
    /// Kept (the router reads which face each piece came from there). `None`: the router runs
    /// solidcore's.
    fn split_faces(
        &self,
        _body: &dyn HeldBody,
        _faces: &[u64],
        _tool: &HeldSplitTool<'_>,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// [`HeldKernel::split_faces`], except that a listed face `tool` misses is left whole and
    /// given back (its id, in the order `faces` lists it) instead of refusing the split; a tool
    /// that misses every listed face is refused. Held by this kernel, with its history over
    /// `[body]` as for [`HeldKernel::split_faces`] (a face left whole is Kept). `None`: the
    /// router asks [`HeldKernel::split_faces`] (every listed face or none).
    fn split_faces_where_crossed(
        &self,
        _body: &dyn HeldBody,
        _faces: &[u64],
        _tool: &HeldSplitTool<'_>,
    ) -> Option<Result<(std::sync::Arc<dyn HeldBody>, Vec<u64>), BackendError>> {
        None
    }

    /// A blend surface between the edge chain picked at `picks_a` on `a` and the one picked at
    /// `picks_b` on `b` (both bodies this kernel holds, the same body or two), leaving each side
    /// with the continuity `orders` gives (the number of derivatives shared with the face the
    /// chain bounds: 0 position, 1 tangent, 2 curvature, up to 4), each side as full as `crown`
    /// says. `align` (a point each side leaves towards) and `seam` (where two closed chains
    /// start) are optional; `samples` stations along the chains (5 to 401). Gives the blend, a
    /// surface body held by this kernel with its history over `[a, b]` (the blend's face new),
    /// and the largest sampled distance from its boundaries to the chains. Sewing it to `a` and
    /// `b` is the router's ([`HeldKernel::stitch`]). `None`: the router runs solidcore's.
    #[allow(clippy::too_many_arguments)]
    fn blend_between(
        &self,
        _a: &dyn HeldBody,
        _picks_a: &[crate::Vec3],
        _b: &dyn HeldBody,
        _picks_b: &[crate::Vec3],
        _orders: [u8; 2],
        _crown: [f64; 2],
        _align: Option<[crate::Vec3; 2]>,
        _seam: Option<[crate::Vec3; 2]>,
        _samples: usize,
    ) -> Option<Result<(std::sync::Arc<dyn HeldBody>, f64), BackendError>> {
        None
    }

    /// The free rim of `body` picked at `at` closed by a face on the surface of `support`'s face
    /// `face` (an id in `support`'s topology; both bodies this kernel holds), the rim's own
    /// curves kept, `tolerance` how far the rim may sit off that surface. Held by this kernel,
    /// with its history over `[body, support]`. `None`: the router runs solidcore's.
    fn patch_edges_on_face(
        &self,
        _body: &dyn HeldBody,
        _at: &[crate::Vec3],
        _support: &dyn HeldBody,
        _face: u64,
        _tolerance: f64,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// `target` deformed by the map that carries face `base_face` of `base` onto face
    /// `control_face` of `control` (faces by the kernel's ids; all three bodies this kernel's),
    /// as `options` says, held by this kernel. `None`: the router runs solidcore's.
    fn morph(
        &self,
        _target: &dyn HeldBody,
        _base: &dyn HeldBody,
        _base_face: u64,
        _control: &dyn HeldBody,
        _control_face: u64,
        _options: &HeldMorph,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// `body` (a body this kernel holds) split into the closed parts on either side of `tool`,
    /// those on its back first, each held by this kernel with its history over `[body]` (its
    /// faces the body's or pieces of them, the section new); a body the tool misses or only nicks
    /// comes back whole. `None`: the router runs solidcore's.
    fn split_body(&self, _body: &dyn HeldBody, _tool: &HeldSplitTool<'_>) -> Option<Result<Vec<std::sync::Arc<dyn HeldBody>>, BackendError>> {
        None
    }

    /// `body` split by the faces `faces` of `sheet` exactly as they are, never extended, `face`
    /// giving the sides (ids in `sheet`'s topology; both bodies this kernel holds): the parts,
    /// those on `face`'s back first, each with its history over `[body]`. Refused unless they cut
    /// it into closed solids. `None`: the router runs solidcore's.
    fn split_body_by_faces(
        &self,
        _body: &dyn HeldBody,
        _sheet: &dyn HeldBody,
        _face: u64,
        _faces: &[u64],
    ) -> Option<Result<Vec<std::sync::Arc<dyn HeldBody>>, BackendError>> {
        None
    }

    /// The surface body `body` split by every face of the surface body `sheet` as it is (never
    /// extended) into its regions, each its own body (both bodies this kernel holds): together
    /// the whole of `body`, each part with its history over `[body]` (each face the face it is a
    /// piece of). `Ok(None)` where the sheet separates no region. `None`: the router runs
    /// solidcore's.
    fn split_sheet_where_it_cuts(
        &self,
        _body: &dyn HeldBody,
        _sheet: &dyn HeldBody,
    ) -> Option<Result<Option<Vec<std::sync::Arc<dyn HeldBody>>>, BackendError>> {
        None
    }

    /// `body` split by every face of the surface body `sheet` as it is, where that cuts it into
    /// closed solids (`Ok(None)` where it does not), `face` (an id in `sheet`'s topology) giving
    /// the sides. `None`: the router runs solidcore's.
    fn split_body_by_sheet_where_it_cuts(
        &self,
        _body: &dyn HeldBody,
        _sheet: &dyn HeldBody,
        _face: u64,
    ) -> Option<Result<Option<Vec<std::sync::Arc<dyn HeldBody>>>, BackendError>> {
        None
    }

    /// The surface body `body` (a body this kernel holds) trimmed by `tool`, keeping what `keep`
    /// says, held by this kernel with its history over `[body]` (each kept face the face it is a
    /// piece of). `None`: the router runs solidcore's.
    fn trim_keep(
        &self,
        _body: &dyn HeldBody,
        _tool: &HeldSplitTool<'_>,
        _keep: crate::TrimKeep<'_>,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The surface bodies `a` and `b` (bodies this kernel holds) trimmed by each other, `a`
    /// keeping what `keep_a` says and `b` what `keep_b` says. Each held by this kernel, with its
    /// history over its own body (`[a]`, `[b]`: each kept face the face it is a piece of). `None`:
    /// the router runs solidcore's. The router always passes `extend` false: a trim that may extend
    /// a surface to meet the other is solidcore's, since this can't be told which sides to extend
    /// ([`crate::ShortSides`]), nor tell what came of them ([`crate::FurtherSide`]).
    fn mutual_trim(
        &self,
        _a: &dyn HeldBody,
        _b: &dyn HeldBody,
        _keep_a: crate::TrimKeep<'_>,
        _keep_b: crate::TrimKeep<'_>,
        _extend: bool,
    ) -> Option<Result<(std::sync::Arc<dyn HeldBody>, std::sync::Arc<dyn HeldBody>), BackendError>> {
        None
    }

    /// As [`Self::mutual_trim`], except `b` is extended only when its gap all along the nearest
    /// boundary edge(s) is at most `max_second_gap` mm (`0.0` never extends it). Returns
    /// [`crate::op_values::SecondTrim::Short`] with the measured gap when `b` stops short beyond
    /// that limit. `None`: the router runs solidcore's.
    fn mutual_trim_extending_first(
        &self,
        _a: &dyn HeldBody,
        _b: &dyn HeldBody,
        _keep_a: crate::TrimKeep<'_>,
        _keep_b: crate::TrimKeep<'_>,
        _extend_a: bool,
        _max_second_gap: f64,
    ) -> Option<Result<crate::op_values::SecondTrim<std::sync::Arc<dyn HeldBody>>, BackendError>> {
        None
    }

    /// The closed `profile` (curves in space) turned `angle` (radians) about the line through
    /// `origin` along `axis`, `cap` closing the ends of a turn short of a whole one, then moved by
    /// `place` when given ([`crate::profiles::Profiles::revolve_curves`]). Held by this kernel,
    /// with its history over no operands. `None`: the router runs solidcore's.
    #[allow(clippy::too_many_arguments)]
    fn revolve_curves(
        &self,
        _profile: &[crate::profiles::ProfileCurve],
        _origin: [f64; 3],
        _axis: [f64; 3],
        _angle: f64,
        _cap: bool,
        _place: Option<&crate::affine::Matrix>,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The closed `profile` moved `distance` along `direction`, its walls straight, `cap`
    /// closing both ends ([`crate::profiles::Profiles::extrude_curves`]). Held by this kernel,
    /// with its history over no operands. `None`: the router runs solidcore's.
    fn extrude_curves(
        &self,
        _profile: &[crate::profiles::ProfileCurve],
        _direction: [f64; 3],
        _distance: f64,
        _cap: bool,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A sheet of planar faces bounded by the closed `loops`
    /// ([`crate::profiles::Profiles::planar_faces`]). Held by this kernel, with its history over
    /// no operands. `None`: the router runs solidcore's.
    fn planar_faces(&self, _loops: &[crate::profiles::ProfileCurve]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A ball of `radius` about `center`, moved by `place` when given
    /// ([`crate::profiles::Profiles::ball`]). Held by this kernel, with its history over no
    /// operands. `None`: the router runs solidcore's.
    fn ball(
        &self,
        _center: [f64; 3],
        _radius: f64,
        _place: Option<&crate::affine::Matrix>,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A body this kernel stored ([`HeldBody::store`]), held by it again: what opening a design
    /// from its model cache reads. An error (another version of the kernel wrote it, say) is a
    /// cache miss: the design replays. `None`: the kernel reads no stored bodies back.
    fn restore(&self, _stored: &StoredBody) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A body this kernel, in this version or an earlier one, wrote to be kept in a design
    /// ([`HeldBody::write_form`]), held by it again. It comes from a file, so it is checked as
    /// anything from outside is. An error names what is wrong: the body is left out with it.
    /// `None`: the kernel reads no such form.
    fn read_form(&self, _form: &crate::KernelForm) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A body solidcore made (or another kernel), given as its record (`exported`, the exchange
    /// format: `docs/design/kernel-layer.md` §3), held by this kernel so an operation the route
    /// sends here runs on it. The router imports a body once and keeps what this gives with it.
    /// The [`Imported`] maps give this kernel's id of each record face and edge, so the router
    /// renumbers an operation's history over the body's record exactly. `None`: this kernel
    /// imports nothing, and an operation on a body it does not hold runs on solidcore, counted.
    fn import(&self, _exported: &Exported) -> Option<Result<Imported, BackendError>> {
        None
    }

    /// A body another kernel wrote in scx's neutral model ([`HeldBody::to_neutral`]), held by
    /// this kernel, with the original's faces and edges against its own, the ones the reading
    /// split or made, and each definition it could not make again. `None`: the kernel does not
    /// read the model.
    #[allow(clippy::wrong_self_convention)]
    fn from_neutral(&self, _given: &crate::NeutralBody) -> Option<Result<crate::HandedOver, BackendError>> {
        None
    }
}

/// A body a kernel imported from a record ([`HeldKernel::import`]): the body as it holds it, and
/// its id of each face and edge of the record, by record index. Each id is one of the body's
/// topology's ([`HeldBody::topology`]), and no two are the same; the router refuses an import
/// that maps otherwise, never guessing a face.
#[derive(Clone, Debug)]
pub struct Imported {
    /// The body, held by the kernel.
    pub body: std::sync::Arc<dyn HeldBody>,
    /// Per record face index, the kernel's id of that face.
    pub faces: Vec<u64>,
    /// Per record edge index, the kernel's id of that edge.
    pub edges: Vec<u64>,
}

/// Where the record of held bodies was read, and how often.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordReads {
    /// Records made from held bodies: one for each body whose record was read.
    pub conversions: u64,
    /// Reads of a held body's record, a body's first included.
    pub reads: u64,
    /// By the line that read, by file and line.
    pub sites: Vec<RecordReadSite>,
}

/// One line that read the record of held bodies ([`RecordReads::sites`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordReadSite {
    /// The file of the line.
    pub file: &'static str,
    /// The line.
    pub line: u32,
    /// The reads it made.
    pub reads: u64,
    /// The records its reads made.
    pub conversions: u64,
}
