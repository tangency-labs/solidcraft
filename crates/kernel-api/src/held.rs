//! A body held in its own kernel's form ([`HeldBody`]).
//!
//! A kernel's result stays in that kernel: the router keeps it behind the body handle and asks
//! the kernel for whatever a caller needs of it.
//!
//! What a viewport needs of a body, the kernel answers itself on its own form: its box, its
//! triangles ([`HeldBody::tessellate`]), the faces a ray meets and which side of the body a
//! point is ([`HeldBody::ray`], [`HeldBody::classify`]). Each answer is optional: a kernel
//! that gives `None` leaves the query unanswered. A kernel that gives its topology names faces
//! by its own ids in the rays and points it answers, and the router numbers them into its
//! canonical order.

use serde::{Deserialize, Serialize};

use crate::handover::{HandedOver, NeutralBody, StepBody};
use crate::history::{EdgeOrigin, FaceProv};
use crate::points::Penetration;
use crate::{BackendError, BackendId, ClassifiedPoint, FaceHit};

/// A held body's triangles ([`HeldBody::tessellate`]): what a viewport draws and picks. A
/// kernel that gives its topology ([`HeldBody::topology`]) names faces by its own ids and gives
/// each edge polyline's id ([`HeldMesh::edge_ids`]), and the router numbers them into its
/// canonical order; one that gives no topology numbers faces and lists edges in that order.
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
    /// the body, each once, in any order). Empty: the edges are in canonical order.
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
/// into canonical order (`docs/native-brep.md`, "Canonical order") by walking it,
/// so a kernel's ids and the order of these lists never reach a name.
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
/// its kernel's topology, any other operand's its canonical indices. The router renumbers it all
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
    /// The body fails, and why, in the check's own words (the tests that failed): one line per
    /// finding, `Kind: detail`, so a caller can compare the kinds with an operand's.
    Invalid(String),
    /// The body passes, with a warning: what the check could not decide (its budget ran out, a
    /// test it left open), or a finding that does not fail a body. The warning names them.
    Warned(String),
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

    /// The body's own form, for the kernel's adapter to find its own type again.
    fn as_any(&self) -> &dyn std::any::Any;

    /// The body in scx's neutral model, for another kernel to take over
    /// ([`HeldKernel::from_neutral`]): faces and edges by this body's ids
    /// ([`HeldBody::topology`]), and what the model does not hold of it by name. The first way
    /// the router tries. `None`: the kernel does not write the model.
    #[allow(clippy::wrong_self_convention)]
    fn to_neutral(&self) -> Option<Result<NeutralBody, BackendError>> {
        None
    }

    /// The body as STEP text, for another kernel to take over when the neutral model is not
    /// given or not read ([`crate::handover`]). `None`: the kernel does not write it.
    fn to_step(&self) -> Option<Result<StepBody, BackendError>> {
        None
    }

    /// The body's tight box, `[min, max]`: the exact box of its faces, edges and vertices, as
    /// an exact measure of the body gives it (a box worked out from control points is not
    /// tight). `None`: not answered.
    fn bounds(&self) -> Option<[[f64; 3]; 2]> {
        None
    }

    /// The body's tolerance (mm): how far apart two of its points may be and still be one, as
    /// the kernel holds it. `None`: not answered.
    fn tolerance(&self) -> Option<f64> {
        None
    }

    /// How many faces and edges the body has. `None`: not answered.
    fn counts(&self) -> Option<(usize, usize)> {
        None
    }

    /// Whether the body is a sheet: an edge of it bounds one face only. `None`: not answered.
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
    /// turning more than `angle` (radians) where one is given. `None`: not answered.
    fn tessellate(&self, _chord: f64, _angle: Option<f64>) -> Option<Result<HeldMesh, BackendError>> {
        None
    }

    /// The faces the ray from `origin` along `direction` meets, nearest first. A kernel that
    /// gives its topology ([`HeldBody::topology`]) names each face by its id there, which the
    /// router numbers; one that gives none, by its canonical index. `None`: not answered.
    fn ray(&self, _origin: [f64; 3], _direction: [f64; 3]) -> Option<Result<Vec<FaceHit>, BackendError>> {
        None
    }

    /// Where `point` is: in the material, outside it, or on a face within the body's
    /// tolerance, the face named as [`HeldBody::ray`] names it. `None`: not answered.
    fn classify(&self, _point: [f64; 3]) -> Option<Result<ClassifiedPoint, BackendError>> {
        None
    }

    /// The body's topology in the kernel's own ids, which the router numbers into canonical
    /// order. `None`: not answered.
    fn topology(&self) -> Option<Result<HeldTopology, BackendError>> {
        None
    }

    /// The history of the operation that made the body, in kernel ids ([`HeldHistory`]). `None`:
    /// the kernel reports none, and the body has no history.
    fn history(&self) -> Option<Result<HeldHistory, BackendError>> {
        None
    }

    /// The surface face `face` (its id in [`HeldBody::topology`]) lies on. `None`: not answered.
    fn face_surface(&self, _face: u64) -> Option<Result<HeldSurface, BackendError>> {
        None
    }

    /// Where vertex `vertex` (its id in [`HeldBody::topology`]) is. `None`: not answered.
    fn vertex_point(&self, _vertex: u64) -> Option<Result<[f64; 3], BackendError>> {
        None
    }

    /// The plane face `face` (its id in [`HeldBody::topology`]) lies on, with its frame, when the
    /// face is flat: a plane, or a B-spline face the kernel finds flat. `Some(Ok(None))`: the face
    /// is not flat. `None`: not answered.
    fn face_plane(&self, _face: u64) -> Option<Result<Option<HeldPlane>, BackendError>> {
        None
    }

    /// The curve edge `edge` (its id in [`HeldBody::topology`]) runs on, over the edge. `None`: not answered.
    fn edge_curve(&self, _edge: u64) -> Option<Result<Box<dyn HeldCurve>, BackendError>> {
        None
    }

    /// The body in the kernel's own serialised form, for the model cache: what the same version
    /// of the kernel reads back as this body exactly, its faces, edges and vertices numbered as
    /// they are. `None`: not stored.
    fn store(&self) -> Option<Result<StoredBody, BackendError>> {
        None
    }

    /// Which way face `face` (its id in [`HeldBody::topology`]) faces: `true` when its normal
    /// out of the material, as the body uses the face, is the normal of the surface
    /// the kernel's own surface of the face gives, by its own parameters, `false`
    /// when it is the reverse. `None`: not answered.
    fn face_sense(&self, _face: u64) -> Option<Result<bool, BackendError>> {
        None
    }

    /// Edge `edge`'s tolerance (mm): how far its curve may stand off the faces it bounds and its
    /// vertices, as the kernel holds it. `None`: not answered.
    fn edge_tolerance(&self, _edge: u64) -> Option<Result<f64, BackendError>> {
        None
    }

    /// Vertex `vertex`'s tolerance (mm): how far the edges that meet there may end from its point,
    /// as the kernel holds it. `None`: not answered.
    fn vertex_tolerance(&self, _vertex: u64) -> Option<Result<f64, BackendError>> {
        None
    }

    /// The body moved by the rigid motion `matrix` (4x4, by columns: rotation, then translation),
    /// held by the kernel: every face, edge and vertex where the move took it, numbered as they
    /// are here, so the move's history is the identity. A kernel gives it only when it moves the
    /// body exactly (a placed copy of a part reads as the part read, moved). `None`: not moved.
    fn moved(&self, _matrix: [[f64; 4]; 4]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The body's volume, area and centre, integrated by its kernel on its exact faces: what
    /// measuring the body reads. `None`: not answered.
    fn mass(&self) -> Option<Result<HeldMass, BackendError>> {
        None
    }

    /// The kernel's own full validity check of the body: what the router asks of a body a
    /// feature keeps (the check at the end of a feature). `faces`: the faces to check, by
    /// [`HeldTopology`] id (`None`: the whole body; a kernel may check the whole body anyway).
    /// `rigor`: the rigor the work runs at (the session's), as the kernel builds at it; the full
    /// check runs either way, and nothing is refused for want of a proof ([`HeldBody::prove`]).
    /// `None`: not checked.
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

    /// Where each of `rays` (`(origin, unit direction)`, finite) first meets the body in front of its
    /// origin, on the exact faces, edges and vertices at the body's tolerance, in order: each ray's own
    /// answer (`Ok(None)`: it meets nothing) or error. What picking a face by a ray asks when the edge
    /// or vertex passed through and the outward normal matter. `None`: not answered.
    fn fire_rays(&self, _rays: &[([f64; 3], [f64; 3])]) -> Option<Vec<Result<Option<HeldRayPick>, BackendError>>> {
        None
    }

    /// The point of face `face` (its [`HeldTopology`] id) nearest `point`, when `point` lies on that
    /// face itself within `tolerance` (mm), on its exact surface and trim; `Ok(None)` when it does not.
    /// What snapping a hole's start onto the face it lies on asks. `None`: not answered.
    fn point_on_face(&self, _face: u64, _point: [f64; 3], _tolerance: f64) -> Option<Result<Option<[f64; 3]>, BackendError>> {
        None
    }

    /// [`HeldBody::point_on_face`] against the face's outer trim loop alone: over an opening in the
    /// face (the mouth of a bore) but not past its edge. What a hole started over the mouth of a bore
    /// asks. `None`: not answered.
    fn point_within_face_outline(&self, _face: u64, _point: [f64; 3], _tolerance: f64) -> Option<Result<Option<[f64; 3]>, BackendError>> {
        None
    }

    /// Whether every face of the body is proved to lie clear of `column`: disjoint from its box, wholly
    /// at or below its plane limit, or radially clear of its cylinder. `Ok(false)` for any doubt. What
    /// a hole's run-on check asks before cutting the body with the column (#2974). `None`: not
    /// answered.
    fn faces_clear_of_run_on(&self, _column: &RunOnColumn) -> Option<Result<bool, BackendError>> {
        None
    }

    /// The unit normal of face `face` (its [`HeldTopology`] id) at `point`, a point of that face,
    /// pointing out of the material (for a face of a sheet, to the side its surface faces), on the
    /// exact face; `Ok(None)` for a point off the face. `Err(Invalid)` where the face has no normal
    /// there (a pole, an apex) or no side that faces out. What a hole's direction from the face it
    /// starts on asks. `None`: not answered.
    fn face_normal_at(&self, _face: u64, _point: [f64; 3]) -> Option<Result<Option<[f64; 3]>, BackendError>> {
        None
    }

    /// The body cut into parts, one per group of `groups`: each group lists lumps by position among the
    /// material regions of [`HeldBody::topology`] (the regions past the infinite one that are not
    /// voids, in its order, which is the canonical order's), and its part is those lumps with the voids
    /// inside them. Each part is held by this kernel, with its history over `[self]` (every face and
    /// edge from the one of this body it is, kept). The router checks every position is a lump before
    /// it asks. `None`: not answered.
    fn parts(&self, _groups: &[Vec<usize>]) -> Option<Result<Vec<std::sync::Arc<dyn HeldBody>>, BackendError>> {
        None
    }

    /// The points of face `face`'s surface (its id in [`HeldBody::topology`]) nearest each of `points`,
    /// in order: on the surface as it runs over the face's parameter box, not held to the face's trims,
    /// each searched from the middle of that box; `None` for a point the kernel finds no nearest for.
    /// What checking a reopened face against its saved shape at points spread over it asks. `None`: not
    /// answered.
    fn face_surface_points(&self, _face: u64, _points: &[[f64; 3]]) -> Option<Result<Vec<Option<[f64; 3]>>, BackendError>> {
        None
    }

    /// The plane a sketch on face `face` (its id in [`HeldBody::topology`]) lies in, for New Sketch's
    /// picker: [`HeldBody::face_plane`]'s answer, and also a blend or a surface of revolution the
    /// kernel finds flat (a disc kept as a revolution), which that query leaves out so its other
    /// callers keep their answers. `Some(Ok(None))`: not flat. `None`: not answered.
    fn sketch_plane(&self, _face: u64) -> Option<Result<Option<HeldPlane>, BackendError>> {
        None
    }

    /// How far the body's kernel lets a piece of a planar edge it reads as a line or an arc lie from
    /// the edge's curve (mm), at the body's size: the tolerance an application compares a projected
    /// edge's ends with. `None`: its kernel gives none.
    fn planar_edges_tolerance(&self) -> Option<Result<f64, BackendError>> {
        None
    }

    /// The body under the affine `matrix` (4x4, by columns) the router does not move as a rigid motion
    /// ([`HeldBody::moved`]): a mirror image, a scaling or a shear. Held by the kernel, with its
    /// history over `[self]` (each face from the face it is: a mirror image may number them afresh).
    /// What Mirror and a scaled copy ask. `None`: not answered.
    fn transformed(&self, _matrix: [[f64; 4]; 4]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The exact area (mm²) of face `face` (its [`HeldTopology`] id), as trimmed, to within `accuracy`
    /// of it (relative), `Ok(None)` when the kernel cannot tell: what telling a face of no area from a
    /// sliver asks. `None`: not answered.
    fn face_area(&self, _face: u64, _accuracy: f64) -> Option<Result<Option<f64>, BackendError>> {
        None
    }

    /// Where the line through `through` along `direction` meets face `face` (its [`HeldTopology`] id),
    /// on the exact trimmed face, never its display triangles: the meeting nearest `through`, on either
    /// side of it. `Ok(None)` when the line misses the face or runs along it. What a place on a face
    /// following the face along its own axis asks (a hole's point on a face an edit moved). `None`: not
    /// answered.
    fn face_line_hit(&self, _face: u64, _through: [f64; 3], _direction: [f64; 3]) -> Option<Result<Option<[f64; 3]>, BackendError>> {
        None
    }

    /// Face `face`'s level (its [`HeldTopology`] id) along `direction`, measured from `origin`, with
    /// the face's own tolerance, when it is a plane square to `direction`; `Ok(None)` when it is not.
    /// What an extrude ended at a picked face (To Object) asks. `None`: not answered.
    fn face_square_level(&self, _face: u64, _direction: [f64; 3], _origin: [f64; 3]) -> Option<Result<Option<crate::SquareFaceLevel>, BackendError>> {
        None
    }

    /// For each of `edges` (its [`HeldTopology`] ids, in order), whether its two faces meet within
    /// `angle` radians (in `(0, π/2)`) all along it, exactly: `Some(true)` a smooth join (a fillet's
    /// boundary, a plane tangent to a cylinder), `Some(false)` a crease somewhere along it (or a cusp,
    /// or an edge with other than two uses), `None` one the kernel leaves undecided, which is then not
    /// taken as smooth. A fillet or chamfer asks it of the edges picked, to refuse rounding a join with
    /// nothing to round. `None`: not answered.
    fn edges_within(&self, _edges: &[u64], _angle: f64) -> Option<Result<Vec<Option<bool>>, BackendError>> {
        None
    }

    /// How far `point` is from the body's faces, each by its [`HeldTopology`] id: the exact distance to
    /// the trimmed face (its rims included, never its display triangles), for every face within `reach`
    /// of it, and perhaps others past the reach, but always the nearest face. What finding the face a
    /// point lies on (a saved pick, a name's face) asks. `None`: not answered.
    fn face_distances(&self, _point: [f64; 3], _reach: f64) -> Option<Result<Vec<(u64, f64)>, BackendError>> {
        None
    }

    /// Certified contact between two bodies held by this kernel. They meet if they share
    /// material or their boundaries come within `tol`, a finite positive length.
    /// [`BackendError::ContactUndecided`] reports an undecided contact. `None`: not answered.
    fn meets(&self, _other: &dyn HeldBody, _tol: f64) -> Option<Result<bool, BackendError>> {
        None
    }

    /// Whether this body and `other` (both this kernel's) share no interior volume, certified:
    /// `Some(true)` apart or touching flush with no overlap, `Some(false)` an overlap proved, `None`
    /// undecided. What an interference or clearance check asks of each pair of parts. `None`: not
    /// answered.
    fn interiors_disjoint(&self, _other: &dyn HeldBody) -> Option<Result<Option<bool>, BackendError>> {
        None
    }

    /// Greatest depth that either body's boundary reaches inside the other body.
    /// Charge the search against `remaining` and name exhaustion in the answer.
    /// The outer `None` leaves the budget to the router to read the records.
    fn penetration(&self, _other: &dyn HeldBody, _tol: f64, _remaining: &mut usize) -> Option<Result<Penetration, BackendError>> {
        None
    }

    /// The point of the faces `faces`, or else of the edges `edges` (its [`HeldTopology`] ids; one list
    /// is empty), nearest `point`, on the exact trimmed faces or edges, and how far it is: `Ok(None)`
    /// when it finds none. What following a picked place on a face asks. `None`: not answered.
    fn closest_to_point(&self, _point: [f64; 3], _faces: &[u64], _edges: &[u64]) -> Option<Result<Option<([f64; 3], f64)>, BackendError>> {
        None
    }

    /// The tangent chain of `seeds` (its [`HeldTopology`] edge ids, each once): the seeds first, in
    /// order, then every other edge that continues one of them tangentially at a shared vertex (within
    /// `angles.join`), until no more do. An edge only one face uses ends a chain, and so do a seam and
    /// a smooth edge (within `angles.smooth`); a chain does not run on into an edge of the other
    /// convexity, nor (with `angles.stop_where_creases_close`) past a vertex where the crease of its
    /// two curved faces closes, nor into an edge of `passed_over` (one a pick passed over: a seam or a
    /// smooth join at a rim's vertex). What a fillet run along a chain asks. `None`: not answered.
    fn edge_chain(&self, _seeds: &[u64], _passed_over: &[u64], _angles: ChainAngles) -> Option<Result<Vec<u64>, BackendError>> {
        None
    }

    /// The body with the two faces either side of each of `edges` (its [`HeldTopology`] ids: edges
    /// between two faces of one shell on one plane) joined into one face, those edges and the vertices
    /// left on no other edge taken away, every other edge kept as it is. What a boolean or a shell asks
    /// after it splits a plane into faces it need not keep apart (the faces of one construction plane).
    /// Held by this kernel, with its history over `[self]` (each face from the faces it is made of).
    /// `Ok(None)` when it joins nothing (the edges cannot be told from the ones kept). `None`: not
    /// answered.
    fn merge_faces(&self, _edges: &[u64]) -> Option<Result<Option<std::sync::Arc<dyn HeldBody>>, BackendError>> {
        None
    }
}

/// A kernel whose bodies the router holds in their own form ([`HeldBody`]), object-safe, so the
/// composition root can hand the router a kernel whose types the router never names: the way a
/// kernel built outside this tree makes bodies. Each operation is optional: `None` means the
/// kernel does not take it.
pub trait HeldKernel: Send + Sync + std::fmt::Debug + 'static {
    /// The kernel's name, as the bodies it holds give it ([`HeldBody::backend`]).
    fn backend(&self) -> BackendId;

    /// A body another kernel wrote in scx's neutral model ([`HeldBody::to_neutral`]), held by
    /// this kernel, with the original's faces and edges against its own, the ones the reading
    /// split or made, and each definition it could not make again. `None`: the kernel does not
    /// read the model.
    #[allow(clippy::wrong_self_convention)]
    fn from_neutral(&self, _body: &NeutralBody) -> Option<Result<HandedOver, BackendError>> {
        None
    }

    /// Another kernel's body, given as STEP text ([`HeldBody::to_step`]), held by this kernel.
    /// `None`: the kernel does not read STEP.
    #[allow(clippy::wrong_self_convention)]
    fn from_step(&self, _body: &StepBody) -> Option<Result<HandedOver, BackendError>> {
        None
    }

    /// The kernel's version, as a bug or crash report records it beside its name
    /// (`docs/design/kernel-layer.md` §5). `None`: the report says "unknown".
    fn version(&self) -> Option<String> {
        None
    }

    /// A primitive solid, held by the kernel. `None`: the kernel does not take it.
    fn primitive(&self, _p: &crate::Primitive) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// `a` with `b` by `op`, both bodies this kernel holds, held by it; `Ok(None)` when nothing
    /// is left. The result gives its history over `[a, b]` ([`HeldBody::history`], origins in
    /// the operands' own ids), which the router renumbers and checks. `None`: the kernel does not take it.
    fn boolean(
        &self,
        _a: &dyn HeldBody,
        _b: &dyn HeldBody,
        _op: crate::BoolOp,
    ) -> Option<Result<Option<std::sync::Arc<dyn HeldBody>>, BackendError>> {
        None
    }

    /// Constant-radius rounds of the edges of `body` (a body this kernel holds) nearest `edges`,
    /// turning at side edges as `turn` says, held by this kernel, with its history over `[body]`.
    /// `None`: the kernel does not take it.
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
    /// rounded; those picks come back with the body. `None`: the kernel does not take it.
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
    /// order), in one blend, held by this kernel. `None`: the kernel does not take it.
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
    /// second as `side` says. `None`: the kernel does not take it.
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

    /// A round of the edge of `body` nearest `edge_at` whose radius follows `law` from the end
    /// nearest `start`, held by this kernel, with its history over `[body]`. One end's radius
    /// may be zero. `None`: the kernel does not take it.
    fn fillet_variable(
        &self,
        _body: &dyn HeldBody,
        _edge_at: crate::Vec3,
        _start: crate::Vec3,
        _law: &RadiusLaw,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// [`HeldKernel::fillet_variable`] along the tangent chain of edges nearest `edges`: `law`
    /// runs over the whole chain from its end nearest `start`, each edge taking the part its
    /// share of the chain's length gives. `None`: the kernel does not take it.
    fn fillet_variable_chain(
        &self,
        _body: &dyn HeldBody,
        _edges: &[crate::Vec3],
        _start: crate::Vec3,
        _law: &RadiusLaw,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A constant round of the edges of `body` nearest `edges` at `radius`; where that is too
    /// large, each edge it does not fit on alone tapered to the room along it. The result held by
    /// this kernel, with its history over `[body]`, and the taper of each edge in `edges`' order
    /// (`None` where the radius stays constant). `None`: the kernel does not take it.
    #[allow(clippy::type_complexity)]
    fn fillet_tapered(
        &self,
        _body: &dyn HeldBody,
        _edges: &[crate::Vec3],
        _radius: f64,
    ) -> Option<Result<(std::sync::Arc<dyn HeldBody>, Vec<Option<EdgeTaper>>), BackendError>> {
        None
    }

    /// Rounds of the edges of `body` nearest `edges` that are `chord` wide across, contact to
    /// contact, their radius following the face angle along each edge; held by this kernel, with
    /// its history over `[body]`; with it the picks whose edges are gone, as
    /// [`HeldKernel::fillet_removing`] gives them. `None`: the kernel does not take it.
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
    /// by this kernel, with its history over `[body]`. `None`: the kernel does not take it.
    fn fillet_g2(&self, _body: &dyn HeldBody, _edges: &[crate::Vec3], _radius: f64) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// Rounds of the edges of `body` nearest `edges` at `radius` whose corners, where three or
    /// more rounded edges meet, are curvature-continuous patches set back from the vertices
    /// nearest each point of `setbacks` by its distance; the rounds' own sections circular, or
    /// curvature-continuous too with `curvature`. Held by this kernel, with its history over
    /// `[body]`; with it the picks whose edges are gone, as [`HeldKernel::fillet_removing`]
    /// gives them. `None`: the kernel does not take it.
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
    /// its history over `[body]`. `None`: the kernel does not take it.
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
    /// the kernel does not take it.
    fn fillet_radii(&self, _body: &dyn HeldBody, _edges: &[(crate::Vec3, f64)]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The corners of `body` at the vertices nearest `vertices` cut off, the cut meeting the
    /// vertex's three edges at `distances` along them; held by this kernel, with its history over
    /// `[body]`. `None`: the kernel does not take it.
    fn chamfer_vertices(
        &self,
        _body: &dyn HeldBody,
        _vertices: &[crate::Vec3],
        _distances: [f64; 3],
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A surface body of the open or closed `chains` on `plane` extruded from `start` to `end`
    /// along its normal, held by this kernel, with its history over no operands. `None`: the
    /// kernel does not take it.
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
    /// with its history over no operands. `None`: the kernel does not take it.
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
    /// kernel, with its history over no operands. `None`: the kernel does not take it.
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
    /// no operands. `None`: the kernel does not take it.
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
    /// with its history over `[body]` (each face and edge the body's). `None`: the kernel does
    /// not take it.
    fn copy_faces(&self, _body: &dyn HeldBody, _at: &[crate::Vec3]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A one-face planar surface whose straight edges at the points `at` move outward in its
    /// plane by `distance`, their neighbours lengthened to meet them; held by this kernel, with its
    /// history over `[body]`. `None`: the kernel does not take it.
    fn extend_edges(&self, _body: &dyn HeldBody, _at: &[crate::Vec3], _distance: f64) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A surface filling the closed loop of the edges of `body` at the points `at`, on the body's
    /// own edges; held by this kernel, with its history over `[body]`. `None`: the kernel does
    /// not take it.
    fn patch_edges(&self, _body: &dyn HeldBody, _at: &[crate::Vec3]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// `body` with the faces `faces` (this kernel's ids) taken away and the gap left open, held
    /// by this kernel, with its history over `[body]`. `None`: the kernel does not take it.
    fn remove_faces(&self, _body: &dyn HeldBody, _faces: &[u64]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A surface body with the faces at the points `at` (every face when none) turned over, held
    /// by this kernel, with its history over `[body]`. `None`: the kernel does not take it.
    fn reverse_faces(&self, _body: &dyn HeldBody, _at: &[crate::Vec3]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The faces of `body` taken apart: each face at a point of `at` (every face when none) a
    /// surface body of its own, and the faces left, if any, one more; each held by this kernel,
    /// with its history over `[body]`. `None`: the kernel does not take it.
    #[allow(clippy::type_complexity)]
    fn unstitch(
        &self,
        _body: &dyn HeldBody,
        _at: &[crate::Vec3],
    ) -> Option<Result<(Vec<std::sync::Arc<dyn HeldBody>>, Option<std::sync::Arc<dyn HeldBody>>), BackendError>> {
        None
    }

    /// `bodies` (all this kernel's) sewn along edges that coincide within `tol` (the kernel's
    /// working tolerance when not positive): one body, a solid when the faces close up, held by
    /// this kernel, with its history over `bodies`. `None`: the kernel does not take it.
    fn stitch(&self, _bodies: &[&dyn HeldBody], _tol: f64) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// Constant-radius rounds of the edges of `body` nearest `edges`, set back from the corners at
    /// the vertices nearest each point of `setbacks` by its distance, with a patch between the
    /// rounds there; held by this kernel. `None`: the kernel does not take it.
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
    /// on, that face carried on. `None`: the kernel does not take it.
    fn chamfer_carrying_face(
        &self,
        _body: &dyn HeldBody,
        _edges: &[crate::Vec3],
        _distance: f64,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// [`HeldKernel::chamfer_sides`], carrying a flat face on as
    /// [`HeldKernel::chamfer_carrying_face`]. `None`: the kernel does not take it.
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
    /// this kernel, with its history over `[body]`. `None`: the kernel does not take it.
    fn chamfer(&self, _body: &dyn HeldBody, _edges: &[crate::Vec3], _distance: f64) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// `body` (a body this kernel holds) hollowed to `thickness`, open at the faces nearest
    /// `open`, held by this kernel, with its history over `[body]`. `None`: the kernel does not take it.
    fn shell(&self, _body: &dyn HeldBody, _open: &[crate::Vec3], _thickness: f64) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A sheet `body` (a body this kernel holds) thickened to `thickness`, to one side or both
    /// (`symmetric`), held by this kernel with its history over `[body]`. `None`: the kernel does not take it.
    fn thicken(&self, _body: &dyn HeldBody, _thickness: f64, _symmetric: bool) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The faces of `body` nearest `at` moved `distance` along their normals, held by this kernel
    /// with its history over `[body]`. `None`: the kernel does not take it.
    fn offset_faces(&self, _body: &dyn HeldBody, _at: &[crate::Vec3], _distance: f64) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The face of `body` nearest `at` with its support turned by `angle` (radians) about the
    /// axis through `origin` along `axis`, then moved by `translate`; the faces round it stay on
    /// their own supports. Held by this kernel with its history over `[body]`. `None`: the kernel does not take it.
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
    /// `[body]`. `None`: the kernel does not take it.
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
    /// `None`: the kernel does not take it.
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
    /// operands. `None`: the kernel does not take it.
    fn sweep_helix(
        &self,
        _plane: &crate::Plane,
        _region: &crate::Region2,
        _helix: &crate::Helix<'_>,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A loft through closed planar `sections` with holes (each a region on its plane), held by
    /// this kernel, with its history over no operands. `None`: the kernel does not take it.
    fn loft_regions(&self, _sections: &[(crate::Plane, crate::Region2)]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A loft from the loop `section` on `plane` to `apex` off it, guided by `rails` fitted as
    /// `fit`, held by this kernel, with its history over no operands. `None`: the kernel does not take it.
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
    /// plane through it parallel to the section's. `None`: the kernel does not take it.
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
    /// says, held by this kernel, with its history over no operands. `None`: the kernel does not take it.
    fn loft(
        &self,
        _sections: &[(crate::Plane, crate::Loop2)],
        _rails: &[Vec<crate::Vec3>],
        _fit: crate::RailFit,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// `regions` on `plane` extruded from `start` to `end` along its normal, side faces as
    /// `sides` says: one body per region that stays apart, in the regions' order, each held by
    /// this kernel with its history over no operands (the side faces swept from the profile's
    /// segments, numbered outer loop then holes, the caps), which the router names the faces'
    /// construction sources by. `None`: the kernel does not take it.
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
    /// operands. `None`: the kernel does not take it.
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
    /// with its history over no operands. `None`: the kernel does not take it.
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
    /// kernel with its history over no operands. `None`: the kernel does not take it.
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
    /// Kept (the router reads which face each piece came from there). `None`: the kernel does not take it.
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
    /// `b` is the router's ([`HeldKernel::stitch`]). `None`: the kernel does not take it.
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
    /// with its history over `[body, support]`. `None`: the kernel does not take it.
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
    /// as `options` says, held by this kernel. `None`: the kernel does not take it.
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
    /// comes back whole. `None`: the kernel does not take it.
    fn split_body(&self, _body: &dyn HeldBody, _tool: &HeldSplitTool<'_>) -> Option<Result<Vec<std::sync::Arc<dyn HeldBody>>, BackendError>> {
        None
    }

    /// `body` split by the faces `faces` of `sheet` exactly as they are, never extended, `face`
    /// giving the sides (ids in `sheet`'s topology; both bodies this kernel holds): the parts,
    /// those on `face`'s back first, each with its history over `[body]`. Refused unless they cut
    /// it into closed solids. `None`: the kernel does not take it.
    fn split_body_by_faces(
        &self,
        _body: &dyn HeldBody,
        _sheet: &dyn HeldBody,
        _face: u64,
        _faces: &[u64],
    ) -> Option<Result<Vec<std::sync::Arc<dyn HeldBody>>, BackendError>> {
        None
    }

    /// `body` split by every face of the surface body `sheet` as it is, where that cuts it into
    /// closed solids (`Ok(None)` where it does not), `face` (an id in `sheet`'s topology) giving
    /// the sides. `None`: the kernel does not take it.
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
    /// piece of). `None`: the kernel does not take it.
    fn trim_keep(
        &self,
        _body: &dyn HeldBody,
        _tool: &HeldSplitTool<'_>,
        _keep: crate::TrimKeep<'_>,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The closed `profile` (curves in space) turned `angle` (radians) about the line through
    /// `origin` along `axis`, `cap` closing the ends of a turn short of a whole one, then moved by
    /// `place` when given (the router's `profiles::revolve_curves`). Held by this kernel,
    /// with its history over no operands. `None`: the kernel does not take it.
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
    /// closing both ends (the router's `profiles::extrude_curves`). Held by this kernel,
    /// with its history over no operands. `None`: the kernel does not take it.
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
    /// (the router's `profiles::planar_faces`). Held by this kernel, with its history over
    /// no operands. `None`: the kernel does not take it.
    fn planar_faces(&self, _loops: &[crate::profiles::ProfileCurve]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A ball of `radius` about `center`, moved by `place` when given
    /// (the router's `profiles::ball`). Held by this kernel, with its history over no
    /// operands. `None`: the kernel does not take it.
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

    /// The union of `bodies` (two or more, all this kernel's) in one operation, held by this
    /// kernel, with its history over `bodies` in order, which the router renumbers and checks: a
    /// feature that unites many bodies at once (the copies of a pattern that meet, say) asks this
    /// instead of one boolean after another. `None`: not answered.
    fn union_all(&self, _bodies: &[&dyn HeldBody]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// The band of the planar face of `body` at `at` that runs `width` wide along the face's outer
    /// loop (`outside`) or its inner loop raised by `height` along the face's outward normal (a
    /// plastic part's lip): the band's walls continue the walls below, the rest of the face stays.
    /// Held by this kernel, with its history over `[body]`, and checked (a band that is not a valid
    /// solid is refused). `None`: not answered.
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

    /// `bodies` (two or more, all this kernel's, each apart from the others: no two meet or
    /// touch) as one body of several pieces, nothing merged or cut: every face is a face of one
    /// of them, as it was. Held by this kernel, with its history over `bodies` (each face from
    /// the face of the piece it is). A pattern of separate copies or a grid of cells is joined
    /// this way. `None`: not answered.
    fn join_pieces(&self, _bodies: &[&dyn HeldBody]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// A tool grown for a cut's clearance: the faces of the closed solid `body` (every face, or
    /// the faces nearest the points `faces`) moved `distance` along their outward normals
    /// (negative: in), the faces around them extended or trimmed to meet them; with `round`,
    /// each edge the move opens rounded with that radius. Held by this kernel, with its history
    /// over `[body]`. `None`: not answered.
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
    /// came from, trimmed differently). `None`: not answered.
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
    /// onto its surface's offset by `distance` along its outward normal and stitched where the
    /// offsets meet within `tolerance` (neighbours meeting smoothly stay joined; across a sharp
    /// edge they come apart); a distance of zero copies the faces. Held by this kernel, with its
    /// history over `[body]` (each face the offset of the face it came from). `None`: not
    /// answered.
    fn offset_surface(
        &self,
        _body: &dyn HeldBody,
        _faces: &[u64],
        _distance: f64,
        _tolerance: f64,
    ) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        None
    }

    /// `region` on `plane` swept along `path`, a path through 3D sketch curves (each spline
    /// exactly, each polyline as its lines), as `options` say, held by this kernel, with its
    /// history over no operands. `None`: not answered.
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
    /// edges (the router's `mirror_symmetric`). `None`: not answered.
    fn mirror_symmetric(&self, _parts: &[&dyn HeldBody], _origin: crate::Vec3, _normal: crate::Vec3) -> Option<Result<bool, BackendError>> {
        None
    }

    /// The surface body `body` split by every face of the surface body `sheet` as it is (never
    /// extended) into its regions, each its own body (both bodies this kernel holds): together
    /// the whole of `body`, each part with its history over `[body]` (each face the face it is a
    /// piece of). `Ok(None)` where the sheet separates no region. `None`: not answered.
    fn split_sheet_where_it_cuts(
        &self,
        _body: &dyn HeldBody,
        _sheet: &dyn HeldBody,
    ) -> Option<Result<Option<Vec<std::sync::Arc<dyn HeldBody>>>, BackendError>> {
        None
    }

    /// The surface bodies `a` and `b` (bodies this kernel holds) trimmed by each other, `a`
    /// keeping what `keep_a` says and `b` what `keep_b` says, one that stops short of the other
    /// extended to meet it first when `extend` is set. Each held by this kernel, with its history
    /// over its own body (`[a]`, `[b]`: each kept face the face it is a piece of). `None`: not answered.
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
}
