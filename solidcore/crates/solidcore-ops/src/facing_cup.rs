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

/// A round side of a tool about the line through a sphere's centre along the travel (the
/// kernel's [`k::Round`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Round {
    /// The side's radius.
    pub radius: f64,
    /// From the sphere's centre to the side's axis, square to the travel.
    pub shift: [f64; 3],
}

/// The sphere a tool ends on (the kernel's [`k::End`]): about the sphere's centre moved by
/// `shift`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct End {
    /// Its radius.
    pub radius: f64,
    /// From the sphere's centre to its centre.
    pub shift: [f64; 3],
}

/// The sphere a tool ends on `offset` past the sphere of `radius` at the crossing `leaving`, at
/// the intersection tolerance `tolerance`: the offset sphere, or the sphere of a round side in
/// `rounds` whose radius it is within the tolerance of (the kernel's [`k::end_sphere`]).
///
/// # Errors
/// [`EndRefused`]: an offset that leaves no sphere, a value not usable.
pub fn end_sphere(
    radius: f64,
    offset: f64,
    leaving: bool,
    tolerance: f64,
    rounds: &[Round],
) -> Result<End, EndRefused> {
    let rounds: Vec<k::Round> = rounds
        .iter()
        .map(|r| k::Round {
            radius: r.radius,
            shift: vec(r.shift),
        })
        .collect();
    k::end_sphere(radius, offset, leaving, tolerance, &rounds).map(|e| End {
        radius: e.radius,
        shift: arr(e.shift),
    })
}

/// The round side of a tool on the cylinder of `radius` about the line through `origin` along
/// `axis`, when that line is the one through `center` along `travel` within `tolerance` over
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
) -> Option<Round> {
    k::coaxial_round(
        vec(center),
        vec(travel),
        vec(origin),
        vec(axis),
        radius,
        reach,
        tolerance,
    )
    .map(|r| Round {
        radius: r.radius,
        shift: arr(r.shift),
    })
}

/// Where the line through `through` along `travel` meets the sphere about `center` of `radius`
/// at the crossing `leaving` (the kernel's [`k::cup_point`]). `None` where it misses it.
#[must_use]
pub fn cup_point(
    center: [f64; 3],
    radius: f64,
    through: [f64; 3],
    travel: [f64; 3],
    leaving: bool,
) -> Option<[f64; 3]> {
    k::cup_point(vec(center), radius, vec(through), vec(travel), leaving).map(arr)
}

/// Points the lines along `travel` crossing a tool's end go through: `center` and an `n - 1` by
/// `n - 1` grid over the box seen along the travel (the kernel's [`k::end_lines`]).
#[must_use]
pub fn end_lines(
    center: [f64; 3],
    travel: [f64; 3],
    box_min: [f64; 3],
    box_max: [f64; 3],
    n: u32,
) -> Option<Vec<[f64; 3]>> {
    k::end_lines(vec(center), vec(travel), vec(box_min), vec(box_max), n)
        .map(|v| v.into_iter().map(arr).collect())
}

/// The foot of `center` on the plane through `start` square to `travel` (the kernel's
/// [`k::foot_on_start`]).
#[must_use]
pub fn foot_on_start(center: [f64; 3], travel: [f64; 3], start: [f64; 3]) -> Option<[f64; 3]> {
    k::foot_on_start(vec(center), vec(travel), vec(start)).map(arr)
}

/// Whether a face with outward `normal` at `at` on the sphere about `center` holds its material
/// inside the sphere (the kernel's [`k::material_inside`]).
#[must_use]
pub fn material_inside(center: [f64; 3], at: [f64; 3], normal: [f64; 3]) -> bool {
    k::material_inside(vec(center), vec(at), vec(normal))
}

/// The sphere nearest `points` and the most they stray from it: `(centre, radius, deviation)`
/// (the kernel's [`k::fit_sphere`]). `None` for points no sphere fits (fewer than four, on a
/// plane).
#[must_use]
pub fn fit_sphere(points: &[[f64; 3]]) -> Option<([f64; 3], f64, f64)> {
    let pts: Vec<Vec3> = points.iter().copied().map(vec).collect();
    k::fit_sphere(&pts).map(|f| (arr(f.center), f.radius, f.deviation))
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
