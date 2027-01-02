//! Developable surfaces laid flat ([`Developables`]): a plane's, a cylinder's or a cone's chart
//! (the map of its parameters onto the plane that keeps lengths) at a depth along its normal,
//! curves of its parameters carried through it, and the cubic pieces that follow a curve
//! carried into the flat, each proved within a tolerance of it. General to any kernel: what a
//! sheet is made of, and where its neutral surface lies through the thickness, is the
//! application's.

use cad_geom::flat_place::{FlatPlace, StraightLine};
use cad_values::{Seg2, Vec2, Vec3};
use solidcore_record::brep::{Curve, Curve2, Surface};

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

/// Flat curves that run on end to end: each with its interval (their z is 0), and whether the last
/// runs on into the first.
pub type FlatChain = (Vec<(Curve, [f64; 2])>, bool);

/// A chain of flat curves wrapped round a surface ([`Developables::wrap_curves`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Wrapped {
    /// Each curve and its interval, in the order given, run the way it was drawn; those with no
    /// length are left out. Where one ends the next starts, at one point (two arcs: but for their
    /// rounding).
    pub curves: Vec<(Curve, [f64; 2])>,
    /// At most how far a curve lies from the exact image of the flat one, mm.
    pub bound: f64,
    /// The least and greatest angle round the axis, in radians and never taken modulo a turn; on a
    /// spline face that closes on itself, the share of the way round its parameter gives, times a turn.
    /// `None` on one that doesn't close.
    pub u: Option<[f64; 2]>,
}

/// Why flat curves are not wrapped ([`Developables::wrap_curves`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WrapRefused {
    /// The curve refused, by its chain and its place in it; `None` for the surface, or the place on it
    /// ([`DevelopRefused::Apex`]: at a cone's apex or past it; [`DevelopRefused::NoDirection`]: on
    /// the axis).
    pub curve: Option<[usize; 2]>,
    /// The refusal.
    pub why: DevelopRefused,
}

/// Why a kernel does not lay a surface's parameters flat ([`Developables`]).
#[derive(Clone, Copy, Debug, PartialEq)]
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
    /// A flat curve that runs behind a cone's apex, seen from where the flat is laid: each point there
    /// has two places on the cone.
    BehindApex,
    /// A point on a surface's axis, about which no direction leads to it; or as near two places of a
    /// spline surface.
    NoDirection,
    /// A spline surface that is curved both ways somewhere, so that it stretches when it is laid flat.
    Stretches {
        /// By about what share of a length, at most, over the whole surface.
        share: f64,
    },
    /// A spline surface with a sharp edge inside it, which doesn't unroll in one piece.
    Crease,
    /// A spline surface that isn't given by straight lines along one of its parameters.
    NoRulings,
    /// A place past an end of a spline surface, across its straight lines: it goes on nowhere.
    PastEnd,
    /// The work was stopped before it had an answer, as nobody waits for it any more.
    Stopped,
    /// The build has no kernel to answer (the stub build, `docs/design/kernel-layer.md` §3).
    NoKernel,
}

/// A kernel's developable surfaces ([`crate::OpKind::Developables`]).
pub trait Developables: Backend {
    /// A piece of a curve's parameter over which the curve is smooth, in the kernel's own form.
    type Smooth: Clone + std::fmt::Debug + PartialEq + Send + Sync;
    /// A spline surface proved to unroll ([`Developables::unroll`]), in the kernel's own form.
    type Wall: Clone + std::fmt::Debug + PartialEq + Send + Sync;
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

    /// The flat `chains` laid on `surface` as `place` says, at their true size: each curve within `target`
    /// mm of its exact image, a line or a circle where that is one. The surface is a cylinder, a cone, or a
    /// spline with a straight line through every point that is proved to unroll.
    ///
    /// # Errors
    ///
    /// [`WrapRefused`]: [`DevelopRefused::Apex`] for a curve that comes within `target` of a cone's
    /// apex (a straight line along the cone's side may end there), or of where a spline's straight lines
    /// meet; [`DevelopRefused::BehindApex`]; [`DevelopRefused::NotCertified`]; for a spline
    /// [`DevelopRefused::Stretches`], [`DevelopRefused::Crease`], [`DevelopRefused::NoRulings`] and
    /// [`DevelopRefused::PastEnd`]; and as [`Developables::chart_point`] for a surface or a curve the
    /// kernel does not read.
    fn wrap_curves(&self, surface: &Surface, place: &FlatPlace, chains: &[FlatChain], target: f64) -> Result<Vec<Wrapped>, WrapRefused>;

    /// The spline `surface` proved to unroll, once for all that is asked of it.
    ///
    /// # Errors
    ///
    /// As [`Developables::wrap_curves`] for the surface.
    fn unroll(&self, surface: &Surface) -> Result<Self::Wall, DevelopRefused>;

    /// The straight line through the point of `wall` nearest `near`, that point its [`StraightLine::on`], the
    /// wall as long along its lines as need be. All its lines have the sense that runs on from each to the
    /// next.
    ///
    /// # Errors
    ///
    /// As [`Developables::wrap_curves`] for the place.
    fn wall_line(&self, wall: &Self::Wall, near: [f64; 3]) -> Result<StraightLine, DevelopRefused>;

    /// The mean direction of the straight lines of `wall`, in their sense, unit ([`StraightLine::up`]).
    fn wall_lean(&self, wall: &Self::Wall) -> [f64; 3];

    /// [`Developables::wrap_curves`] on a spline surface that is unrolled already.
    ///
    /// # Errors
    ///
    /// As [`Developables::wrap_curves`].
    fn wrap_on_wall(&self, wall: &Self::Wall, place: &FlatPlace, chains: &[FlatChain], target: f64) -> Result<Vec<Wrapped>, WrapRefused>;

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
