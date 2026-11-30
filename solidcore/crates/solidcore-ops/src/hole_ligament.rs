//! The solid wall around a round hole ([`hole_ligament`]), and the line helpers a fastener
//! check asks of a hole's axis ([`parallel`], [`on_line`], [`coaxial`], [`behind`]). The kernel
//! does the work ([`solidcore::eval::hole_ligament`]): it reads the hole off the body's faces,
//! measures from them to the body's other faces and decides which of those have material behind
//! them. The body gives it only what its own faces tell ([`HoleBody`]: the faces' shapes, the
//! exact distances); nothing here computes.

use solidcore::eval::hole_ligament as k;

pub use k::{HoleBody, HoleLigament, Ligament, Near, Piece, MAX_NAMED, MAX_ROUNDS};

/// The hole of a body of `size` (the diagonal of its bounding box, in mm) about the line
/// through `origin` along the unit `axis` whose nearest end lies within `reach` mm of `origin`
/// along the axis, and the wall around it: the shortest distance from the hole's cylinders and
/// cones to the body's other faces that have material behind them, leaving out the planes
/// square to the axis. Only cylinders and cones up to `max_radius` count as the hole. `None`
/// when no such hole is about that line.
///
/// # Errors
/// What `body`'s [`HoleBody::closest`] gives.
pub fn hole_ligament<B: HoleBody>(
    body: &B,
    size: f64,
    origin: [f64; 3],
    axis: [f64; 3],
    reach: f64,
    max_radius: f64,
) -> Result<Option<HoleLigament>, B::Error> {
    k::hole_ligament(body, size, origin, axis, reach, max_radius)
}

/// Whether `direction` is `axis` or its opposite, each a unit vector, within `tol`.
#[must_use]
pub fn parallel(direction: [f64; 3], axis: [f64; 3], tol: f64) -> bool {
    k::parallel(direction, axis, tol)
}

/// Whether `point` lies within `tol` mm of the line through `origin` along the unit `axis`.
#[must_use]
pub fn on_line(origin: [f64; 3], axis: [f64; 3], point: [f64; 3], tol: f64) -> bool {
    k::on_line(origin, axis, point, tol)
}

/// Whether a part seated at `point`, its own axis `direction`, is coaxial with the line through
/// `origin` along `axis`: `direction` is `axis` either way round within `axis_tol` and `point`
/// is within `line_tol` mm of the line.
#[must_use]
pub fn coaxial(
    origin: [f64; 3],
    axis: [f64; 3],
    point: [f64; 3],
    direction: [f64; 3],
    axis_tol: f64,
    line_tol: f64,
) -> bool {
    k::coaxial(origin, axis, point, direction, axis_tol, line_tol)
}

/// Whether `point` is at or behind `origin` along `axis`, to within `tol` mm: not in front of
/// it, the way a tool along `axis` goes.
#[must_use]
pub fn behind(origin: [f64; 3], axis: [f64; 3], point: [f64; 3], tol: f64) -> bool {
    k::behind(origin, axis, point, tol)
}
