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

/// The foot of `center` on the plane through `start` square to `travel` (the kernel's
/// [`k::foot_on_start`]).
#[must_use]
pub fn foot_on_start(center: [f64; 3], travel: [f64; 3], start: [f64; 3]) -> Option<[f64; 3]> {
    k::foot_on_start(vec(center), vec(travel), vec(start)).map(arr)
}

/// The point of the sphere about `center` of `radius` toward the middle of the box `lo`..`hi`
/// (the kernel's [`k::toward_middle`]).
#[must_use]
pub fn toward_middle(
    center: [f64; 3],
    radius: f64,
    lo: [f64; 3],
    hi: [f64; 3],
) -> Option<[f64; 3]> {
    k::toward_middle(vec(center), radius, vec(lo), vec(hi)).map(arr)
}

/// Whether `p` lies in a body's material by `foot`, the nearest point of its boundary, and the
/// outward `normal` there (the kernel's [`k::inside_by_foot`]).
#[must_use]
pub fn inside_by_foot(p: [f64; 3], foot: [f64; 3], normal: [f64; 3], scale: f64) -> Option<bool> {
    k::inside_by_foot(vec(p), vec(foot), vec(normal), scale)
}

/// The factor two bodies are enlarged by so two of their surfaces `gap` apart lie clear of their
/// intersection tolerance `tolerance` for a boolean to tell apart (the kernel's
/// [`k::check_scale`]). `None` where the gap is too small to check.
#[must_use]
pub fn check_scale(gap: f64, tolerance: f64) -> Option<f64> {
    k::check_scale(gap, tolerance)
}

/// Whether a boolean of a body of volume `before` that built one of volume `built` made the
/// change `want - before` it must (the kernel's [`k::volumes_agree`]).
#[must_use]
pub fn volumes_agree(before: f64, built: f64, want: f64) -> bool {
    k::volumes_agree(before, built, want)
}

/// A bound on how far the B-spline surface on `u_knots` by `v_knots` with homogeneous control
/// points `net` strays from the sphere about `center` of `radius` anywhere, its patches split
/// while their bound is above `enough` (the kernel's [`k::sphere_deviation_bound`]). `None` for
/// a net that is not a valid B-spline surface.
#[must_use]
pub fn sphere_deviation_bound(
    u_knots: &[f64],
    v_knots: &[f64],
    net: &[Vec<[f64; 4]>],
    center: [f64; 3],
    radius: f64,
    enough: f64,
) -> Option<f64> {
    k::sphere_deviation_bound(u_knots, v_knots, net, vec(center), radius, enough)
}

/// The sphere nearest `points` and the most they stray from it: `(centre, radius, deviation)`
/// (the kernel's [`k::fit_sphere`]). `None` for points no sphere fits (fewer than four, on a
/// plane).
#[must_use]
pub fn fit_sphere(points: &[[f64; 3]]) -> Option<([f64; 3], f64, f64)> {
    let pts: Vec<Vec3> = points.iter().copied().map(vec).collect();
    k::fit_sphere(&pts).map(|f| (arr(f.center), f.radius, f.deviation))
}

/// The most a coarse sphere fit may stray at `tolerance` before [`coarse_fit_rejects`] can refuse
/// it (the kernel's [`k::coarse_deviation_limit`]).
#[must_use]
pub fn coarse_deviation_limit(tolerance: f64) -> f64 {
    k::coarse_deviation_limit(tolerance)
}

/// Whether a coarse fit at `center` with midrange deviation `off` is refused at `tolerance` (the
/// kernel's [`k::coarse_fit_rejects`]).
#[must_use]
pub fn coarse_fit_rejects(center: [f64; 3], points: &[[f64; 3]], off: f64, tolerance: f64) -> bool {
    let pts: Vec<Vec3> = points.iter().copied().map(vec).collect();
    k::coarse_fit_rejects(vec(center), &pts, off, tolerance)
}

/// Samples along one knot span when a sphere is proposed (the kernel's [`k::SAMPLES_PER_SPAN`]).
pub use k::SAMPLES_PER_SPAN;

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
