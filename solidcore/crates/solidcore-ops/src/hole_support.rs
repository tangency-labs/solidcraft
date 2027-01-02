//! The flat face around a hole: from the rim of the hole's wall, out over the chamfers that widen
//! it, to the face a screw head or a washer sits on. The walk and its geometry are the kernel's
//! ([`solidcore::query::circle_edge::flat_support`]); ops converts.

use solidcore::query::circle_edge::{self, SupportArc, SupportRim, SupportSurface};
use solidcore::{Point3, Vec3};

/// A whole circular rim of a face.
#[derive(Clone, Copy, Debug)]
pub struct HoleRim(SupportRim);

/// What the walk can cross or end on.
#[derive(Clone, Copy, Debug)]
pub enum HoleSide {
    /// An internal cone's unit axis, pointing in the direction it widens.
    WideningCone([f64; 3]),
    /// A plane's unit normal out of the material.
    Plane([f64; 3]),
}

/// The flat face a hole opens on.
#[derive(Clone, Copy, Debug)]
pub struct HoleSupport {
    /// The flat face's index.
    pub face: usize,
    /// A point on its circular rim.
    pub point: [f64; 3],
    /// The rim's centre.
    pub center: [f64; 3],
    /// The direction out of the material.
    pub outward: [f64; 3],
    /// The rim's radius.
    pub radius: f64,
    /// Whether the walk crossed any cone.
    pub widened: bool,
}

fn vector([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

fn array(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// Edge `edge` as a rim, where it is a whole circle: its `ends` meet within `tolerance`.
pub fn whole_rim(
    edge: usize,
    ends: [[f64; 3]; 2],
    center: [f64; 3],
    radius: f64,
    tolerance: f64,
) -> Option<HoleRim> {
    let [start, end] = ends.map(vector);
    circle_edge::whole_support_rim(edge, start, end, vector(center), radius, tolerance).map(HoleRim)
}

/// One of the edges a rim is cut into: an arc of a circle.
#[derive(Clone, Copy, Debug)]
pub struct RimArc {
    /// Where the edge starts.
    pub start: [f64; 3],
    /// The circle's centre.
    pub center: [f64; 3],
    /// The circle's radius.
    pub radius: f64,
    /// The angle the edge spans, radians.
    pub angle: f64,
}

/// The rim the edges in `arcs` make together, named by `edge`: they go once round one circle,
/// within `tolerance` ([`circle_edge::joined_support_rim`]).
pub fn joined_rim(edge: usize, arcs: &[RimArc], tolerance: f64) -> Option<HoleRim> {
    let arcs: Vec<_> = arcs
        .iter()
        .map(|a| SupportArc {
            start: vector(a.start),
            center: vector(a.center),
            radius: a.radius,
            angle: a.angle,
        })
        .collect();
    circle_edge::joined_support_rim(edge, &arcs, tolerance).map(HoleRim)
}

/// The flat face reached from the whole rim of face `wall` nearest `near`, over internal cones
/// that widen. `rims` gives a face's whole circular rims, `across` the face on the other side of
/// an edge, and `side` what a face is. `None` for an interrupted rim, a cone that narrows, and a
/// face that is not flat or not square to the cones' axis.
pub fn flat_support(
    wall: usize,
    near: [f64; 3],
    tolerance: f64,
    rims: impl Fn(usize) -> Vec<HoleRim>,
    across: impl Fn(usize, usize) -> Option<usize>,
    side: impl Fn(usize) -> Option<HoleSide>,
) -> Option<HoleSupport> {
    let found = circle_edge::flat_support(
        wall,
        vector(near),
        tolerance,
        |f| rims(f).into_iter().map(|r| r.0).collect(),
        across,
        |f| {
            side(f).map(|s| match s {
                HoleSide::WideningCone(axis) => SupportSurface::WideningCone(vector(axis)),
                HoleSide::Plane(normal) => SupportSurface::Plane(vector(normal)),
            })
        },
    )?;
    Some(HoleSupport {
        face: found.face,
        point: array(found.rim.point),
        center: array(found.rim.center),
        outward: array(found.outward),
        radius: found.rim.radius,
        widened: found.widened,
    })
}
