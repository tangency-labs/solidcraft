//! How far a face reaches along any direction (not upstream): what [`super::p1::proved_face_box`]
//! proves along the world's axes, for a proof that two solids lie apart along a direction of
//! their own (`boolean::apart_across`).
//!
//! A face lies in the hull of a few points (its surface's piece's control points, or its
//! boundary curves'), grown by a zone. Such a hull stands off a round one: the control points of
//! a whole circle are the corners of a square round it, up to 41% farther out than the circle. So
//! an arc also has its whole circle or ellipse, and a cone its circles at the ends of its face,
//! whose reach along a direction is exact; the nearer of the two bounds counts.
//!
//! Deviations: not upstream.

use super::p1::{plane_face_boundary, probe, proved_domain};
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::certified::gamma;
use crate::geom::extent1d::Extent1d;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::surface::cone::p1::Cone;
use crate::surface::surface::SurfaceKind;
use crate::topology::face::p2 as fp2;
use crate::topology::{edge, Brep, FaceId};

/// An ellipse: its centre and its two half axes as vectors.
#[derive(Clone, Copy, Debug)]
struct Ring {
    centre: Point3,
    half_x: Vec3,
    half_y: Vec3,
}

/// A part of a face that lies in the hull of `points`, and, where it has any, in that of
/// `rings`, both grown by `grown`.
#[derive(Clone, Debug)]
pub(crate) struct Held {
    points: Vec<Point3>,
    rings: Vec<Ring>,
    grown: f64,
}

impl Held {
    /// The part held by `points`, their coordinates within `slack` of exact, and by `rings`, and
    /// grown by `zone`. The products of a reach round by at most a few units in the last place of
    /// the coordinates' size, which is added. `None` without points or with one that is not finite.
    fn new(points: Vec<Point3>, slack: f64, rings: Vec<Ring>, zone: f64) -> Option<Self> {
        let size = points
            .iter()
            .chain(rings.iter().flat_map(|r| [&r.centre, &r.half_x, &r.half_y]))
            .map(|p| p.x.abs() + p.y.abs() + p.z.abs())
            .fold(0.0_f64, f64::max);
        // (a point within `slack` in each coordinate is within twice it)
        let grown = zone + 2.0 * slack + gamma(ROUNDINGS) * size;
        (!points.is_empty() && grown.is_finite()).then_some(Self {
            points,
            rings,
            grown,
        })
    }

    /// The most `x · d` can be over this part, for a unit `d`.
    pub(crate) fn reach(&self, d: Vec3) -> f64 {
        let hull = most(self.points.iter().map(|p| p.dot(d)));
        let round = most(self.rings.iter().map(|r| {
            let (x, y) = (r.half_x.dot(d), r.half_y.dot(d));
            r.centre.dot(d) + (x * x + y * y).sqrt()
        }));
        let nearer = if self.rings.is_empty() {
            hull
        } else {
            hull.min(round)
        };
        nearer + self.grown
    }
}

/// More roundings than the reach of a point or a ring, and the making of a ring from its curve
/// or cone, take.
const ROUNDINGS: usize = 64;

/// The largest of `values`; minus infinity of none.
pub(crate) fn most(values: impl Iterator<Item = f64>) -> f64 {
    values.fold(f64::NEG_INFINITY, f64::max)
}

/// Parts that together hold every point of face `f` of `b` within the tolerances of the face, its
/// edges and its vertices, or `None` when none are proved: a face on a plane by its boundary, any
/// other by its surface over the domain that holds it, just as [`super::p1::proved_face_box`]
/// boxes them, and with its `scratch`.
///
/// # Errors
///
/// A cancellation. Any other failure gives `None`.
pub(crate) fn proved_face_hulls(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    scratch: &mut Option<Brep>,
) -> Result<Option<Vec<Held>>> {
    let Some(Some(surface)) = probe(fp2::surface(b, f))? else {
        return Ok(None);
    };
    if matches!(surface.kind(), SurfaceKind::Plane(_)) {
        let Some(boundary) = plane_face_boundary(k, b, f, scratch)? else {
            return Ok(None);
        };
        let mut parts = Vec::new();
        if !boundary.vertices.is_empty() {
            parts.push(Held::new(boundary.vertices, 0.0, Vec::new(), boundary.zone));
        }
        for (e, interval) in boundary.edges {
            let Some(Some(curve)) = probe(edge::curve(b, e))? else {
                return Ok(None);
            };
            parts.push(held_curve(k, curve, &interval, boundary.zone)?);
        }
        return Ok(parts
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .filter(|parts| !parts.is_empty()));
    }
    // how far the definition the net approximates may lie from it
    let bound = surface.procedural_definition().map_or(0.0, |d| d.bound());
    if !(bound.is_finite() && bound >= 0.0) {
        return Ok(None);
    }
    let Some((domain, zone)) = proved_domain(k, b, f, scratch)? else {
        return Ok(None);
    };
    let Some(Some((rows, slack))) = probe(surface.certified_hull(k, &domain))? else {
        return Ok(None);
    };
    let points: Vec<Point3> = rows.into_iter().flatten().collect();
    let rings = match surface.kind() {
        SurfaceKind::Cone(cone) => end_rings(cone, &points),
        _ => Vec::new(),
    };
    Ok(Held::new(points, slack, rings, zone + bound).map(|held| vec![held]))
}

/// The part of `curve` over `interval`, grown by `zone`.
///
/// # Errors
///
/// A cancellation.
fn held_curve(k: &Kernel, curve: &Curve, interval: &Extent1d, zone: f64) -> Result<Option<Held>> {
    if let Some(points) = curve.piece_hull_points(interval) {
        let slack = most(points.iter().map(|&(_, e)| e)).max(0.0);
        let rings = match curve.kind() {
            CurveKind::Ellipse(e) => vec![Ring {
                centre: e.position.origin(),
                half_x: e.position.x_axis() * e.radius_x,
                half_y: e.position.y_axis() * e.radius_y,
            }],
            _ => Vec::new(),
        };
        let points = points.into_iter().map(|(p, _)| p).collect();
        return Ok(Held::new(points, slack, rings, zone));
    }
    let Some(Some(x)) = probe(curve.certified_bounding_box(k, interval))? else {
        return Ok(None);
    };
    Ok(Held::new(x.corners().to_vec(), 0.0, Vec::new(), zone))
}

/// The two circles of `cone` level with the lowest and the highest of `points` along its axis,
/// whose hull holds the part of the cone in the points' hull: the radius is linear in the height,
/// and the points' hull reaches no lower and no higher than they do.
fn end_rings(cone: &Cone, points: &[Point3]) -> Vec<Ring> {
    let frame = &cone.rev.position;
    let axis = frame.z_axis();
    let height = |p: &Point3| (*p - frame.origin()).dot(axis);
    let highest = most(points.iter().map(height));
    let lowest = -most(points.iter().map(|p| -height(p)));
    [lowest, highest]
        .into_iter()
        .map(|h| Ring {
            centre: frame.origin() + axis * h,
            half_x: frame.x_axis() * cone.radius(h),
            half_y: frame.y_axis() * cone.radius(h),
        })
        .collect()
}
