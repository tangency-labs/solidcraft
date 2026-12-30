//! Developable surfaces laid flat ([`Developables`]): a plane's, a cylinder's or a cone's chart
//! (the map of its parameters onto the plane that keeps lengths) at a depth along its normal,
//! curves of its parameters carried through it, and the cubic pieces that follow a curve
//! carried into the flat, each proved within a tolerance of it. General to any kernel: what a
//! sheet is made of, and where its neutral surface lies through the thickness, is the
//! application's.

use cad_values::projection::Projection;
use cad_values::{Plane, Seg2, Vec2, Vec3};
use solidcore_record::brep::{Brep, Curve, Curve2, Surface};

use crate::Backend;

/// A curve of a surface's parameters laid flat ([`Developables::flatten_curves`]).
#[derive(Clone, Debug, PartialEq)]
pub enum FlatEdge {
    /// A line or a circular arc, exact up to the rounding of its ends.
    Seg(Seg2),
    /// The curve's control points carried by a linear chart: the same kind of curve, exact up to
    /// the rounding of its points.
    Curve(Curve2),
    /// Cubic spans in order, each proved within the target of the curve laid flat.
    Spans(Vec<Seg2>),
}

/// Why a kernel does not lay a surface's parameters flat ([`Developables`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevelopRefused {
    /// A cylinder's radius, or its radius at the depth, is not above 0.
    Radius,
    /// A cone's half angle is not strictly between 0 and a quarter turn.
    HalfAngle,
    /// A point on a cone's apex, or past it at the depth, where the chart has no direction.
    Apex,
    /// A curve no spans within the kernel's budget are proved to follow within the target.
    NotCertified,
    /// A number of the surface, the depth or a point that is not finite.
    NotFinite,
    /// A surface or curve the chart does not read: not a plane, a cylinder or a cone, or a curve
    /// that is not a B-spline of its parameters.
    Unreadable,
    /// The build has no kernel to answer (the stub build, `docs/design/kernel-layer.md` §3).
    NoKernel,
}

/// Where a body's face is laid flat ([`Developables::flatten_face`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlattenOnto {
    /// The plane it is laid in: the flat's coordinates are the plane's.
    pub plane: Plane,
    /// The point of the face that is followed: its image is the plane's point nearest it.
    pub at: Vec3,
    /// The direction at that point whose image takes the plane's +x. `None` keeps the plane's own x
    /// axis where it is (its y axis, where x stands too steeply on the face).
    pub along: Option<Vec3>,
    /// The face as seen from inside the body, not from outside.
    pub inside: bool,
}

/// A face laid flat ([`Developables::flatten_face`]).
#[derive(Clone, Debug, PartialEq)]
pub enum FlatFace {
    /// A plane face: the plane in which it already lies as its flat, so its edges are read there as
    /// they are.
    Plane(Plane),
    /// The edges of any other face's loops, in the plane's coordinates, each one curve.
    Loops(Vec<Vec<Projection>>),
}

/// A small piece of a stretched face, for a picture of where it stretches ([`StretchedFace::pieces`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StretchPiece {
    /// Three corners just off the face, on the side it faces, so that the piece is drawn over it.
    pub corners: [Vec3; 3],
    /// The face's unit normals there.
    pub normals: [Vec3; 3],
    /// The piece's area in the flat over its area on the face: 1.02 is 2 % more in the flat.
    pub area: f64,
}

/// A face laid flat with stretch ([`Developables::stretch_face`]).
#[derive(Clone, Debug, PartialEq)]
pub struct StretchedFace {
    /// The curves of each outline in turn, in the plane's coordinates, the longest outline first.
    pub loops: Vec<Vec<Projection>>,
    /// The least and the largest ratio of a length in the flat to its length on the face: 1.02 is
    /// 2 % longer in the flat.
    pub stretch: [f64; 2],
    /// The flat's area over the face's.
    pub area: f64,
    /// The face in small pieces, each with its own stretch.
    pub pieces: Vec<StretchPiece>,
}

/// Why a kernel does not lay a face flat ([`Developables::flatten_face`]).
#[derive(Clone, Debug, PartialEq)]
pub enum FlattenRefused {
    /// The surface curves both ways: no flat of it keeps its lengths.
    Stretches,
    /// The direction stands square to the face.
    Direction,
    /// The point is a cone's tip, where the face has no direction.
    Tip,
    /// The face runs all the way round without a seam to cut it open at.
    NoSeam,
    /// Anything else, in the kernel's words.
    Other(String),
    /// The build has no kernel to answer.
    NoKernel,
}

/// A kernel's developable surfaces ([`crate::OpKind::Developables`]).
pub trait Developables: Backend {
    /// A piece of a curve's parameter over which the curve is smooth, in the kernel's own form.
    type Smooth: Clone + std::fmt::Debug + PartialEq + Send + Sync;
    /// The relative rounding a cubic piece's control points carry ([`Developables::hermite_cubic`]).
    const HERMITE_ROUNDING: f64;

    /// The flat point of `surface`'s parameters `uv`, the surface laid flat at `depth` along its
    /// normal (its neutral surface).
    ///
    /// # Errors
    ///
    /// [`DevelopRefused`]: a chart the surface at that depth does not have, or a number that is
    /// not finite.
    fn chart_point(&self, surface: &Surface, depth: f64, uv: [f64; 2]) -> Result<[f64; 2], DevelopRefused>;
    /// The parameters of the flat point `p`: [`Developables::chart_point`] undone. On a cone the
    /// angle is in the turn nearest `near_u`.
    ///
    /// # Errors
    ///
    /// As [`Developables::chart_point`].
    fn chart_param(&self, surface: &Surface, depth: f64, p: [f64; 2], near_u: f64) -> Result<[f64; 2], DevelopRefused>;
    /// The chart's partial derivatives at `uv`, `[∂/∂u, ∂/∂v]`.
    ///
    /// # Errors
    ///
    /// As [`Developables::chart_point`].
    fn chart_jacobian(&self, surface: &Surface, depth: f64, uv: [f64; 2]) -> Result<[[f64; 2]; 2], DevelopRefused>;
    /// Each curve of `surface`'s parameters laid flat at `depth`, in order: exactly where the
    /// chart keeps it a line, an arc or a Bézier of its kind, else by cubic spans each proved
    /// within `target` of it.
    ///
    /// # Errors
    ///
    /// As [`Developables::chart_point`]; [`DevelopRefused::NotCertified`] for a curve no spans
    /// within the kernel's budget are proved to follow within `target`.
    fn flatten_curves(&self, surface: &Surface, depth: f64, curves: &[Curve2], target: f64) -> Result<Vec<FlatEdge>, DevelopRefused>;
    /// Face `face` of `record` laid flat in a plane without stretch, a full round of a cylinder or a
    /// cone cut open at its seam: exactly where its kind keeps it, else within `target`.
    ///
    /// # Errors
    ///
    /// [`FlattenRefused`]: a face that does not lie flat without stretch, or cannot be placed so.
    fn flatten_face(&self, record: &Brep, face: usize, onto: &FlattenOnto, target: f64) -> Result<FlatFace, FlattenRefused>;

    /// Face `face` of `record`, one that may curve both ways, laid flat in a plane with as little
    /// stretch as it takes and that spread evenly: an approximation, its outlines' curves within
    /// `target` of the flat they are read from. A full round is cut open at its seam, unless the face
    /// closes over a pole (a dome), which opens at its rim.
    ///
    /// # Errors
    ///
    /// [`FlattenRefused`]: a face with no outline to open it at, or one that cannot be placed so.
    fn stretch_face(&self, record: &Brep, face: usize, onto: &FlattenOnto, target: f64) -> Result<StretchedFace, FlattenRefused>;

    /// The pieces of `curve` from parameter `span[0]` to `span[1]` over which it is smooth, in
    /// order, each with bounds on its first four derivatives. `None` for a curve whose pieces
    /// cannot be had or a range it does not cover.
    fn smooth_pieces(&self, curve: &Curve, span: [f64; 2]) -> Option<Vec<Self::Smooth>>;
    /// The piece of the parameter.
    fn smooth_span(&self, piece: &Self::Smooth) -> [f64; 2];
    /// At least the length of each of the curve's first four derivatives anywhere on the piece.
    fn smooth_rates(&self, piece: &Self::Smooth) -> [f64; 4];
    /// At most how far a point of the piece lies from the curve at the same parameter.
    fn smooth_slack(&self, piece: &Self::Smooth) -> f64;
    /// The curve's point and first derivative at `t`.
    fn smooth_at(&self, piece: &Self::Smooth, t: f64) -> Option<(Vec3, Vec3)>;
    /// A bound on the length of the fourth derivative of a map of a curve, from bounds on the
    /// curve's first four derivatives and the map's.
    fn hermite_fourth(&self, c: [f64; 4], g: [f64; 4]) -> f64;
    /// How far a cubic piece over a step `h` lies at most from the carried curve it follows.
    fn hermite_remainder(&self, h: f64, fourth: f64) -> f64;
    /// The parameters across `span`, in order, between which cubic pieces stand proved within
    /// `tol` of the curve they follow, `off(t0, t1)` bounding the piece from `t0` to `t1`.
    fn hermite_nodes(&self, off: &dyn Fn(f64, f64) -> Option<f64>, span: [f64; 2], tol: f64) -> Option<Vec<f64>>;
    /// The cubic from `p0`, leaving it at the rate `d0`, to `p3`, reaching it at the rate `d3`,
    /// over a step `h` of the parameter.
    fn hermite_cubic(&self, p0: Vec2, d0: Vec2, p3: Vec2, d3: Vec2, h: f64) -> Seg2;
}
