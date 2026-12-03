//! Developable surfaces laid flat ([`Developables`]): the map from a plane's, a cylinder's or a
//! cone's parameters to the surface developed onto the plane ([`FlatMap`]), a region carried
//! through it, and the cubic pieces that follow a curve carried into the flat, each proved
//! within a tolerance of it. General to any kernel: what a sheet is made of, and where its
//! neutral surface lies through the thickness, is the application's.

use cad_values::{Region2, Seg2, Vec2, Vec3};
use solidcore_record::brep::Curve;

use crate::Backend;

/// From a developable surface's parameters to the surface laid flat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FlatMap {
    /// A plane: its parameters are its own coordinates.
    Same,
    /// A cylinder of this radius: length along the axis stays, and the angle round it becomes
    /// arc length.
    Roll {
        /// The radius of the surface that is laid flat.
        radius: f64,
    },
    /// A cone: (distance from the apex along a ruling, angle round the axis) to polar
    /// coordinates in the flat.
    Cone {
        /// How far the surface that is laid flat is moved along the rulings.
        shift: f64,
        /// The sine of the cone's half angle: what the angle round the axis is scaled by.
        scale: f64,
    },
}

/// Why a region is not laid flat ([`Developables::flat_region`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlatRefusal {
    /// A cone's region reaches its apex, where the map has no direction.
    ConeApex,
    /// A line across a cone's parameters needs more cubic pieces than the kernel follows it by.
    ConeSpiral,
}

/// A kernel's developable surfaces ([`crate::OpKind::Developables`]).
pub trait Developables: Backend {
    /// A piece of a curve's parameter over which the curve is smooth, in the kernel's own form.
    type Smooth: Clone + std::fmt::Debug + PartialEq + Send + Sync;
    /// The relative rounding a cubic piece's control points carry ([`Developables::hermite_cubic`]).
    const HERMITE_ROUNDING: f64;

    /// Where the surface's point of parameters `p` lies in the flat.
    fn flat_point(&self, map: &FlatMap, p: Vec2) -> Vec2;
    /// The parameters of the flat's point `p`: [`Developables::flat_point`] undone. A cone's
    /// angle is the one nearest `near` (radians round its axis).
    fn flat_param(&self, map: &FlatMap, p: Vec2, near: f64) -> Vec2;
    /// The parameter direction `v` at `p`, laid flat, as a unit vector: `None` for a direction
    /// of no length.
    fn flat_dir(&self, map: &FlatMap, p: Vec2, v: Vec2) -> Option<Vec2>;
    /// The region laid flat, and for every segment of each of its loops the index of the
    /// segment of the region's own loop it came from.
    fn flat_region(&self, map: &FlatMap, region: &Region2) -> Result<(Region2, Vec<Vec<usize>>), FlatRefusal>;
    /// The circular arc about `center` from angle `start` through `sweep` as exact conics.
    fn arc_as_conics(&self, center: Vec2, radius: f64, start: f64, sweep: f64) -> Vec<Seg2>;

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
