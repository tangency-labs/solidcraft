//! The plug that runs a chamfer's cone on to its apex once the face it ran into is deleted, from
//! the kernel's [`solidcore::cone_plug`] primitive (which computes every point and height): the
//! application turns the profile about the axis and adds the plug to the body with a boolean.
//! This module only takes and gives coordinates as plain arrays.

use solidcore::cone_plug as k;
use solidcore::Vec3;

/// A cone ([`k::Cone`]): apex, unit axis away from the apex, half-angle, and whether its face is
/// convex.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cone {
    /// The apex.
    pub v: [f64; 3],
    /// The unit axis, away from the apex.
    pub a: [f64; 3],
    /// The half-angle, in radians.
    pub half: f64,
    /// Whether the face is convex.
    pub convex: bool,
}

/// A cylinder ([`k::Cylinder`]): a point on its axis, the axis's unit direction, its radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cylinder {
    /// A point on the axis.
    pub o: [f64; 3],
    /// The axis's unit direction.
    pub a: [f64; 3],
    /// The radius.
    pub r: f64,
}

/// A face's plane `n · p = d` and whether the face stays ([`k::EndPlane`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EndPlane {
    /// The unit normal.
    pub n: [f64; 3],
    /// The offset along `n`.
    pub d: f64,
    /// Whether the face stays.
    pub kept: bool,
}

/// The plug ([`k::Plug`]), in plain coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct Plug {
    /// The profile, `(radius, height)` counter-clockwise: the point `(ρ, h)` is
    /// `origin + x · ρ + axis · h`.
    pub profile: Vec<[f64; 2]>,
    /// The profile's origin.
    pub origin: [f64; 3],
    /// The unit direction of the profile's radius.
    pub x: [f64; 3],
    /// The unit axis the profile turns about.
    pub axis: [f64; 3],
    /// A point inside the plug the caller confirms the body holds as air.
    pub inside: [f64; 3],
    /// A point on the deleted faces the caller confirms lies on the body's boundary.
    pub middle: [f64; 3],
    /// Points just past the end plane the caller confirms the body holds as air where
    /// `beyond_air`, else as material.
    pub beyond: Vec<[f64; 3]>,
    /// Whether the points `beyond` are air.
    pub beyond_air: bool,
    /// The cone past a deleted floor, down to its apex, as a profile like `profile`: material the
    /// caller takes away once the plug is added. `None` where the cone needs none.
    pub cut: Option<Vec<[f64; 2]>>,
}

fn v(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn a(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// [`k::plug`]: the plug that runs the cone `cones` lie on to its apex where the deleted walls
/// `walls` met it at the points `rims`, down to the planes `ends`, whose faces' other edges pass
/// through `reach`; `tol` the distance under which two points are one. `None` when the faces are not that shape.
#[must_use]
pub fn plug(
    cones: &[Cone],
    rims: &[[f64; 3]],
    walls: &[Cylinder],
    ends: &[EndPlane],
    reach: &[[f64; 3]],
    tol: f64,
) -> Option<Plug> {
    let cones: Vec<k::Cone> = cones
        .iter()
        .map(|c| k::Cone {
            v: v(c.v),
            a: v(c.a),
            half: c.half,
            convex: c.convex,
        })
        .collect();
    let rims: Vec<Vec3> = rims.iter().map(|&p| v(p)).collect();
    let walls: Vec<k::Cylinder> = walls
        .iter()
        .map(|w| k::Cylinder {
            o: v(w.o),
            a: v(w.a),
            r: w.r,
        })
        .collect();
    let ends: Vec<k::EndPlane> = ends
        .iter()
        .map(|e| k::EndPlane {
            n: v(e.n),
            d: e.d,
            kept: e.kept,
        })
        .collect();
    let reach: Vec<Vec3> = reach.iter().map(|&p| v(p)).collect();
    let p = k::plug(&cones, &rims, &walls, &ends, &reach, tol)?;
    Some(Plug {
        profile: p.profile,
        origin: a(p.origin),
        x: a(p.x),
        axis: a(p.axis),
        inside: a(p.inside),
        middle: a(p.middle),
        beyond: p.beyond.into_iter().map(a).collect(),
        beyond_air: p.beyond_air,
        cut: p.cut,
    })
}
