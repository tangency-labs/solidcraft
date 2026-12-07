//! The router's developable surfaces ([`solidcraft_kernel_api::Developables`]): a surface's
//! chart at a depth, curves of its parameters carried through it, and the cubic pieces that
//! follow a curve carried into the flat.

use solidcraft_kernel_api::record::brep::{Curve, Curve2, Surface};
use solidcraft_kernel_api::record::{Seg2, Vec2, Vec3};
use solidcraft_kernel_api::{Developables, OpKind};

pub use solidcraft_kernel_api::developables::{DevelopRefused, FlatEdge};

use crate::{Which, which};
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The relative rounding a cubic piece's control points carry ([`cubic`]): the kernel's. This
/// build holds solidcore only, so it is solidcore's, known when it is compiled.
pub const ROUNDING: f64 = <Solidcore as Developables>::HERMITE_ROUNDING;

/// The flat point of `surface`'s parameters `uv`, the surface laid flat at `depth` along its
/// normal.
///
/// # Errors
/// [`DevelopRefused`]: a chart the surface at that depth does not have, or a number that is not
/// finite.
pub fn chart_point(surface: &Surface, depth: f64, uv: [f64; 2]) -> Result<[f64; 2], DevelopRefused> {
    match which(OpKind::Developables) {
        Which::Solidcore => Solidcore.chart_point(surface, depth, uv),
    }
}

/// The parameters of the flat point `p`: [`chart_point`] undone. On a cone the angle is in the
/// turn nearest `near_u`.
///
/// # Errors
/// As [`chart_point`].
pub fn chart_param(surface: &Surface, depth: f64, p: [f64; 2], near_u: f64) -> Result<[f64; 2], DevelopRefused> {
    match which(OpKind::Developables) {
        Which::Solidcore => Solidcore.chart_param(surface, depth, p, near_u),
    }
}

/// The chart's partial derivatives at `uv`, `[∂/∂u, ∂/∂v]`.
///
/// # Errors
/// As [`chart_point`].
pub fn chart_jacobian(surface: &Surface, depth: f64, uv: [f64; 2]) -> Result<[[f64; 2]; 2], DevelopRefused> {
    match which(OpKind::Developables) {
        Which::Solidcore => Solidcore.chart_jacobian(surface, depth, uv),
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
        Which::Solidcore => Solidcore.flatten_curves(surface, depth, curves, target),
    }
}

/// A piece of a curve's parameter over which the curve is smooth ([`smooth_pieces`]), in the
/// form of the kernel that found it.
#[derive(Clone, Debug, PartialEq)]
pub struct Smooth(<Solidcore as Developables>::Smooth);

impl Smooth {
    /// The piece of the parameter.
    #[must_use]
    pub fn span(&self) -> [f64; 2] {
        Solidcore.smooth_span(&self.0)
    }

    /// At least the length of each of the curve's first four derivatives anywhere on the piece.
    #[must_use]
    pub fn rates(&self) -> [f64; 4] {
        Solidcore.smooth_rates(&self.0)
    }

    /// At most how far a point of the piece lies from the curve at the same parameter.
    #[must_use]
    pub fn slack(&self) -> f64 {
        Solidcore.smooth_slack(&self.0)
    }

    /// The curve's point and first derivative at `t`.
    #[must_use]
    pub fn at(&self, t: f64) -> Option<(Vec3, Vec3)> {
        Solidcore.smooth_at(&self.0, t)
    }
}

/// The pieces of `curve` across `span` over which it is smooth, in order, each with bounds on
/// its first four derivatives. `None` for a curve whose pieces cannot be had.
pub fn smooth_pieces(curve: &Curve, span: [f64; 2]) -> Option<Vec<Smooth>> {
    match which(OpKind::Developables) {
        Which::Solidcore => Solidcore.smooth_pieces(curve, span).map(|p| p.into_iter().map(Smooth).collect()),
    }
}

/// A bound on the length of the fourth derivative of a map of a curve.
pub fn fourth(c: [f64; 4], g: [f64; 4]) -> f64 {
    match which(OpKind::Developables) {
        Which::Solidcore => Solidcore.hermite_fourth(c, g),
    }
}

/// How far a cubic piece over a step `h` lies at most from the carried curve it follows.
pub fn remainder(h: f64, fourth: f64) -> f64 {
    match which(OpKind::Developables) {
        Which::Solidcore => Solidcore.hermite_remainder(h, fourth),
    }
}

/// The parameters across `span`, in order, between which cubic pieces stand proved within `tol`
/// of the curve they follow.
pub fn nodes(off: impl Fn(f64, f64) -> Option<f64>, span: [f64; 2], tol: f64) -> Option<Vec<f64>> {
    match which(OpKind::Developables) {
        Which::Solidcore => Solidcore.hermite_nodes(&off, span, tol),
    }
}

/// The cubic from `p0`, leaving it at the rate `d0`, to `p3`, reaching it at the rate `d3`, over
/// a step `h` of the parameter.
pub fn cubic(p0: Vec2, d0: Vec2, p3: Vec2, d3: Vec2, h: f64) -> Seg2 {
    match which(OpKind::Developables) {
        Which::Solidcore => Solidcore.hermite_cubic(p0, d0, p3, d3, h),
    }
}
