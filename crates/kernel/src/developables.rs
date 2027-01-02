//! The router's developable surfaces ([`solidcraft_kernel_api::Developables`]): a surface's
//! chart at a depth, curves of its parameters carried through it, and the cubic pieces that
//! follow a curve carried into the flat.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::Developables;
use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::record::brep::{Curve, Curve2, Surface};
use solidcraft_kernel_api::record::{Seg2, Vec2, Vec3};

pub use cad_geom::flat_place::{FlatPlace, StraightLine};
pub use solidcraft_kernel_api::developables::{DevelopRefused, FlatChain, FlatEdge, WrapRefused, Wrapped};

#[cfg(not(feature = "solidcore"))]
use crate::stub::{Never, unanswered};
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The relative rounding a cubic piece's control points carry ([`cubic`]): the kernel's. This
/// build holds solidcore only, so it is solidcore's, known when it is compiled.
#[cfg(feature = "solidcore")]
pub const ROUNDING: f64 = <Solidcore as Developables>::HERMITE_ROUNDING;
/// The stub build makes no cubic pieces, so their rounding is not a number.
#[cfg(not(feature = "solidcore"))]
pub const ROUNDING: f64 = f64::NAN;

/// The flat point of `surface`'s parameters `uv`, the surface laid flat at `depth` along its
/// normal.
///
/// # Errors
/// [`DevelopRefused`]: a chart the surface at that depth does not have, or a number that is not
/// finite.
pub fn chart_point(surface: &Surface, depth: f64, uv: [f64; 2]) -> Result<[f64; 2], DevelopRefused> {
    match which(OpKind::Developables) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.chart_point(surface, depth, uv),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(DevelopRefused::NoKernel),
    }
}

/// The parameters of the flat point `p`: [`chart_point`] undone. On a cone the angle is in the
/// turn nearest `near_u`.
///
/// # Errors
/// As [`chart_point`].
pub fn chart_param(surface: &Surface, depth: f64, p: [f64; 2], near_u: f64) -> Result<[f64; 2], DevelopRefused> {
    match which(OpKind::Developables) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.chart_param(surface, depth, p, near_u),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(DevelopRefused::NoKernel),
    }
}

/// The chart's partial derivatives at `uv`, `[∂/∂u, ∂/∂v]`.
///
/// # Errors
/// As [`chart_point`].
pub fn chart_jacobian(surface: &Surface, depth: f64, uv: [f64; 2]) -> Result<[[f64; 2]; 2], DevelopRefused> {
    match which(OpKind::Developables) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.chart_jacobian(surface, depth, uv),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(DevelopRefused::NoKernel),
    }
}

/// Each curve of `surface`'s parameters laid flat at `depth`, in order: exactly where the chart
/// keeps its kind, else by cubic spans each proved within `target` of it.
///
/// # Errors
/// As [`chart_point`]; [`DevelopRefused::NotCertified`] for a curve no spans within the kernel's
/// budget are proved to follow within `target`.
pub fn flatten_curves(surface: &Surface, depth: f64, curves: &[Curve2], target: f64) -> Result<Vec<FlatEdge>, DevelopRefused> {
    match which(OpKind::Developables) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.flatten_curves(surface, depth, curves, target),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(DevelopRefused::NoKernel),
    }
}

/// The flat `chains` laid on `surface`, a cylinder, a cone or a spline that unrolls, as `place` says, at
/// their true size: each curve within `target` mm of its exact image, a line or a circle where that is
/// one.
///
/// # Errors
/// [`WrapRefused`]: [`DevelopRefused::Apex`] for a curve that comes within `target` of a cone's apex,
/// [`DevelopRefused::BehindApex`], [`DevelopRefused::NotCertified`], a spline's own refusals
/// ([`Developables::wrap_curves`]), and as [`chart_point`] for a surface or a curve the kernel does not read.
pub fn wrap_curves(surface: &Surface, place: &FlatPlace, chains: &[FlatChain], target: f64) -> Result<Vec<Wrapped>, WrapRefused> {
    match which(OpKind::Developables) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.wrap_curves(surface, place, chains, target),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(WrapRefused { curve: None, why: DevelopRefused::NoKernel }),
    }
}

/// A spline surface proved to unroll ([`unroll`]), in the form of the kernel that proved it: for any number
/// of questions and wraps.
#[derive(Clone, Debug, PartialEq)]
pub struct Wall(WallForm);

#[cfg(feature = "solidcore")]
type WallForm = <Solidcore as Developables>::Wall;
// The stub build unrolls nothing, so it holds none.
#[cfg(not(feature = "solidcore"))]
type WallForm = Never;

/// The spline `surface` proved to unroll.
///
/// # Errors
/// As [`wrap_curves`] for the surface.
pub fn unroll(surface: &Surface) -> Result<Wall, DevelopRefused> {
    match which(OpKind::Developables) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.unroll(surface).map(Wall),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(DevelopRefused::NoKernel),
    }
}

impl Wall {
    /// The straight line through the point of the wall nearest `near`, that point its [`StraightLine::on`];
    /// the wall goes on along its lines past its ends. All its lines have one sense, that runs on from each to
    /// the next.
    ///
    /// # Errors
    /// As [`wrap_curves`] for the place.
    pub fn line_at(&self, near: [f64; 3]) -> Result<StraightLine, DevelopRefused> {
        #[cfg(feature = "solidcore")]
        return Solidcore.wall_line(&self.0, near);
        #[cfg(not(feature = "solidcore"))]
        match self.0 {}
    }

    /// The mean direction of its straight lines, in their sense ([`StraightLine::up`]).
    #[must_use]
    pub fn lean(&self) -> [f64; 3] {
        #[cfg(feature = "solidcore")]
        return Solidcore.wall_lean(&self.0);
        #[cfg(not(feature = "solidcore"))]
        match self.0 {}
    }

    /// [`wrap_curves`] on this wall.
    ///
    /// # Errors
    /// As [`wrap_curves`].
    pub fn wrap(&self, place: &FlatPlace, chains: &[FlatChain], target: f64) -> Result<Vec<Wrapped>, WrapRefused> {
        #[cfg(feature = "solidcore")]
        return Solidcore.wrap_on_wall(&self.0, place, chains, target);
        #[cfg(not(feature = "solidcore"))]
        match self.0 {}
    }
}

/// A piece of a curve's parameter over which the curve is smooth ([`smooth_pieces`]), in the
/// form of the kernel that found it.
#[derive(Clone, Debug, PartialEq)]
pub struct Smooth(SmoothForm);

#[cfg(feature = "solidcore")]
type SmoothForm = <Solidcore as Developables>::Smooth;
// The stub build finds no smooth pieces, so it holds none.
#[cfg(not(feature = "solidcore"))]
type SmoothForm = Never;

impl Smooth {
    /// The piece of the parameter.
    #[must_use]
    pub fn span(&self) -> [f64; 2] {
        #[cfg(feature = "solidcore")]
        return Solidcore.smooth_span(&self.0);
        #[cfg(not(feature = "solidcore"))]
        match self.0 {}
    }

    /// At least the length of each of the curve's first four derivatives anywhere on the piece.
    #[must_use]
    pub fn rates(&self) -> [f64; 4] {
        #[cfg(feature = "solidcore")]
        return Solidcore.smooth_rates(&self.0);
        #[cfg(not(feature = "solidcore"))]
        match self.0 {}
    }

    /// At most how far a point of the piece lies from the curve at the same parameter.
    #[must_use]
    pub fn slack(&self) -> f64 {
        #[cfg(feature = "solidcore")]
        return Solidcore.smooth_slack(&self.0);
        #[cfg(not(feature = "solidcore"))]
        match self.0 {}
    }

    /// The curve's point and first derivative at `t`.
    #[must_use]
    pub fn at(&self, t: f64) -> Option<(Vec3, Vec3)> {
        #[cfg(feature = "solidcore")]
        return Solidcore.smooth_at(&self.0, t);
        #[cfg(not(feature = "solidcore"))]
        match self.0 {}
    }
}

/// The pieces of `curve` across `span` over which it is smooth, in order, each with bounds on
/// its first four derivatives. `None` for a curve whose pieces cannot be had.
pub fn smooth_pieces(curve: &Curve, span: [f64; 2]) -> Option<Vec<Smooth>> {
    match which(OpKind::Developables) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.smooth_pieces(curve, span).map(|p| p.into_iter().map(Smooth).collect()),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// A bound on the length of the fourth derivative of a map of a curve.
pub fn fourth(c: [f64; 4], g: [f64; 4]) -> f64 {
    match which(OpKind::Developables) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.hermite_fourth(c, g),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("developables::fourth", f64::NAN),
    }
}

/// How far a cubic piece over a step `h` lies at most from the carried curve it follows.
pub fn remainder(h: f64, fourth: f64) -> f64 {
    match which(OpKind::Developables) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.hermite_remainder(h, fourth),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("developables::remainder", f64::NAN),
    }
}

/// The parameters across `span`, in order, between which cubic pieces stand proved within `tol`
/// of the curve they follow.
pub fn nodes(off: impl Fn(f64, f64) -> Option<f64>, span: [f64; 2], tol: f64) -> Option<Vec<f64>> {
    match which(OpKind::Developables) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.hermite_nodes(&off, span, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The cubic from `p0`, leaving it at the rate `d0`, to `p3`, reaching it at the rate `d3`, over
/// a step `h` of the parameter.
pub fn cubic(p0: Vec2, d0: Vec2, p3: Vec2, d3: Vec2, h: f64) -> Seg2 {
    match which(OpKind::Developables) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.hermite_cubic(p0, d0, p3, d3, h),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("developables::cubic", Seg2::Line { a: Vec2::new(f64::NAN, f64::NAN), b: Vec2::new(f64::NAN, f64::NAN) }),
    }
}
