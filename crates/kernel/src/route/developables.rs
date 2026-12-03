//! The router's developable surfaces ([`solidcraft_kernel_api::Developables`]): a surface's
//! parameters laid flat, a region carried through the map, and the cubic pieces that follow a
//! curve carried into the flat.

use solidcore_record::brep::Curve;
use solidcore_record::{Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel_api::{Developables, OpKind};

pub use solidcraft_kernel_api::developables::{FlatMap, FlatRefusal};

use super::{Which, which};
use crate::backend::Solidcore;

/// The relative rounding a cubic piece's control points carry ([`cubic`]): the kernel's. This
/// build holds solidcore only, so it is solidcore's, known when it is compiled.
pub const ROUNDING: f64 = <Solidcore as Developables>::HERMITE_ROUNDING;

/// Where the surface's point of parameters `p` lies in the flat.
pub fn flat_point(map: &FlatMap, p: Vec2) -> Vec2 {
    match which(OpKind::Developables) {
        Which::Solidcore => Solidcore.flat_point(map, p),
    }
}

/// The parameters of the flat's point `p`; a cone's angle is the one nearest `near`.
pub fn flat_param(map: &FlatMap, p: Vec2, near: f64) -> Vec2 {
    match which(OpKind::Developables) {
        Which::Solidcore => Solidcore.flat_param(map, p, near),
    }
}

/// The parameter direction `v` at `p`, laid flat, as a unit vector.
pub fn flat_dir(map: &FlatMap, p: Vec2, v: Vec2) -> Option<Vec2> {
    match which(OpKind::Developables) {
        Which::Solidcore => Solidcore.flat_dir(map, p, v),
    }
}

/// The region laid flat, and for every segment of each of its loops the index of the segment
/// of the region's own loop it came from.
///
/// # Errors
/// [`FlatRefusal`]: a cone's region that reaches its apex, or a line the kernel does not follow
/// within its budget of pieces.
pub fn flat_region(map: &FlatMap, region: &Region2) -> Result<(Region2, Vec<Vec<usize>>), FlatRefusal> {
    match which(OpKind::Developables) {
        Which::Solidcore => Solidcore.flat_region(map, region),
    }
}

/// The circular arc about `center` from angle `start` through `sweep` as exact conics.
pub fn arc_as_conics(center: Vec2, radius: f64, start: f64, sweep: f64) -> Vec<Seg2> {
    match which(OpKind::Developables) {
        Which::Solidcore => Solidcore.arc_as_conics(center, radius, start, sweep),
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
