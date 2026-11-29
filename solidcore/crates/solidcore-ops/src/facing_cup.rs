//! The half of a sphere a tool run along a travel ends on, as a sheet's section: the kernel's
//! [`solidcore::geom::facing_cup`] on records' numbers (#23669). Ops converts.

use solidcore::geom::facing_cup as k;
use solidcore::geom::vector3d::Vec3;

fn vec([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// A cup's section ([`k::Cup`]), in the plane through `origin` spanned by `x` (the travel, unit)
/// and `y` (square to it, unit), revolved a full turn about the line through `origin` along `x`:
/// the arc about the origin of `radius` from angle `start` sweeping `sweep` to the rim at
/// `(0, radius)`, then the line from there to `(skirt, radius)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cup {
    /// The sphere's centre.
    pub origin: [f64; 3],
    /// The travel (unit).
    pub x: [f64; 3],
    /// Square to `x` (unit).
    pub y: [f64; 3],
    /// The sphere's radius.
    pub radius: f64,
    /// The arc's start angle in the frame.
    pub start: f64,
    /// The arc's sweep from `start` to the rim.
    pub sweep: f64,
    /// Where the skirt ends along `x`.
    pub skirt: f64,
}

/// Whether the point `near` of the sphere about `center` of `radius` lies where a line along
/// `travel` comes out of the ball (`true`) or goes in (`false`), a point on the rim coming out
/// (the kernel's [`k::sphere_crossing`]). `None` for a travel or radius that is not usable.
#[must_use]
pub fn sphere_crossing(
    center: [f64; 3],
    radius: f64,
    near: [f64; 3],
    travel: [f64; 3],
) -> Option<bool> {
    k::sphere_crossing(vec(center), radius, vec(near), vec(travel))
}

/// The radius of the sphere `offset` past the sphere of `radius` at the crossing `leaving`
/// (the kernel's [`k::offset_radius`]). `None` where it has no size.
#[must_use]
pub fn offset_radius(radius: f64, offset: f64, leaving: bool) -> Option<f64> {
    k::offset_radius(radius, offset, leaving)
}

pub use k::EndRefused;

/// The intersection tolerance of two bodies whose records state the tolerances `a` and `b` (the
/// kernel's [`k::pair_tolerance`]).
#[must_use]
pub fn pair_tolerance(a: f64, b: f64) -> f64 {
    k::pair_tolerance(a, b)
}

/// The radius of the sphere a tool ends on `offset` past the sphere of `radius` at the crossing
/// `leaving`, as the kernel can cut at it at the intersection tolerance `tolerance`, the radius of
/// a round side of the tool in `rounds` within the tolerance of it taken for it (the kernel's
/// [`k::end_radius`]).
///
/// # Errors
/// [`EndRefused`]: an offset under the tolerance, one that leaves no sphere, a value not usable.
pub fn end_radius(
    radius: f64,
    offset: f64,
    leaving: bool,
    tolerance: f64,
    rounds: &[f64],
) -> Result<f64, EndRefused> {
    k::end_radius(radius, offset, leaving, tolerance, rounds)
}

/// The radius of a round side of a tool, the cylinder of `radius` about the line through `origin`
/// along `axis`, when that line is the one through `center` along `travel` within `tolerance` over
/// `reach` (the kernel's [`k::coaxial_round`]).
#[must_use]
pub fn coaxial_round(
    center: [f64; 3],
    travel: [f64; 3],
    origin: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    reach: f64,
    tolerance: f64,
) -> Option<f64> {
    k::coaxial_round(
        vec(center),
        vec(travel),
        vec(origin),
        vec(axis),
        radius,
        reach,
        tolerance,
    )
}

/// The cup ending a tool on the sphere about `center` of `radius` run along `travel` at the
/// crossing `leaving`, its skirt reaching past the box `box_min`..`box_max` (the kernel's
/// [`k::facing_cup`]). `None` for a travel or radius that is not usable.
#[must_use]
pub fn facing_cup(
    center: [f64; 3],
    radius: f64,
    travel: [f64; 3],
    leaving: bool,
    box_min: [f64; 3],
    box_max: [f64; 3],
) -> Option<Cup> {
    k::facing_cup(
        vec(center),
        radius,
        vec(travel),
        leaving,
        vec(box_min),
        vec(box_max),
    )
    .map(|c| Cup {
        origin: arr(c.origin),
        x: arr(c.x),
        y: arr(c.y),
        radius: c.radius,
        start: c.start,
        sweep: c.sweep,
        skirt: c.skirt,
    })
}
