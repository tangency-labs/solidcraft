//! (not upstream) Every edge of a convex part of plane faces rounded at the size where the
//! rounds' ball fills the part across: what is left is that ball, or the capsule about a
//! segment.
//!
//! Rounding every edge of a convex part with one ball keeps the union of the balls inside it,
//! its opening ([docs/generic-blend.md](../../../../docs/generic-blend.md) §3.2): the part's
//! inward offset by the radius, `E` (the points at least `r` from every face plane), grown by
//! the ball again. Below the size that takes a face whole, `E` is a solid and the fillet
//! sessions build the rounds. At the size where the faces are taken whole `E` has no volume:
//! a polygon (a plate rounded at half its thickness, the full round the sessions build in two
//! turns), a segment or a point. There each edge's two corner balls are one, every round has no
//! length, and the sessions refuse the rounds as taking the faces whole. [`plan`] names `E`
//! where it is a point (the result is the ball about it) or a segment (the cylinder of the
//! radius about it, closed by the half balls at its ends); the caller builds that.
//!
//! `E` is found from its vertices: each three face planes, offset by the radius, that meet in
//! one point lying within the edges' tolerance of every offset half-space. Within that
//! tolerance a size is one coincidence with the limit (a cube rounded a part per billion over or
//! under half its side is the same ball): the points within it of each other are one, a
//! segment's end the middle of the points there, and the radius named is the limit's, the least
//! distance from that point to a face plane. A polygon or a solid `E`, or none (rounds past the
//! limit), is not planned.
//!
//! Volumes: the ball `4 pi r^3 / 3`; the capsule over a segment of length `l`,
//! `pi r^2 l + 4 pi r^3 / 3`.
//!
//! Deviations: not a port.

use crate::blend::fillet_overflow::outward_plane;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::topology::{edge, Brep, EdgeId};

/// What the ball of every edge's round fills ([`plan`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Filled {
    /// The ball about `centre`.
    Ball {
        /// Its centre.
        centre: Point3,
        /// Its radius.
        radius: f64,
    },
    /// The capsule about the segment between `ends`: the cylinder about it, the half balls at
    /// its ends.
    Capsule {
        /// The segment's ends.
        ends: [Point3; 2],
        /// Its radius.
        radius: f64,
    },
}

/// One face plane: its outward unit normal `n` and offset `d` (`n . x <= d` inside).
#[derive(Clone, Copy, Debug)]
struct Plane {
    n: Point3,
    d: f64,
}

/// The point where three planes `n . x = d` meet; `None` where two are (nearly) parallel.
fn meet(a: Plane, b: Plane, c: Plane) -> Option<Point3> {
    let bc = b.n.cross(c.n);
    let det = a.n.dot(bc);
    if det.abs().is_nan() || det.abs() < 1e-9 {
        return None;
    }
    Some((bc * a.d + c.n.cross(a.n) * b.d + a.n.cross(b.n) * c.d) * (1.0 / det))
}

/// `E` of the module doc for the face `planes` and the radius `r`, within `tol`.
fn filled(planes: &[Plane], r: f64, tol: f64) -> Option<Filled> {
    let offset: Vec<Plane> = planes
        .iter()
        .map(|p| Plane { n: p.n, d: p.d - r })
        .collect();
    let mut points: Vec<Point3> = Vec::new();
    for (i, &a) in offset.iter().enumerate() {
        for (j, &b) in offset.iter().enumerate().skip(i + 1) {
            for &c in offset.iter().skip(j + 1) {
                let Some(p) = meet(a, b, c) else {
                    continue;
                };
                if [p.x, p.y, p.z].iter().all(|x| x.is_finite())
                    && offset.iter().all(|q| q.n.dot(p) <= q.d + tol)
                {
                    points.push(p);
                }
            }
        }
    }
    let first = *points.first()?;
    let farthest = |from: Point3| {
        points
            .iter()
            .copied()
            .max_by(|x, y| (*x - from).length().total_cmp(&(*y - from).length()))
    };
    let a = farthest(first)?;
    let b = farthest(a)?;
    // the least distance from a point to a face plane: the radius of the ball there
    let room = |p: Point3| {
        planes
            .iter()
            .map(|q| q.d - q.n.dot(p))
            .fold(f64::INFINITY, f64::min)
    };
    // the middle of the points within the tolerance of `p`
    let middle = |p: Point3| {
        let near: Vec<Point3> = points
            .iter()
            .copied()
            .filter(|q| (*q - p).length() <= tol)
            .collect();
        let n = near.len().max(1) as f64;
        near.into_iter()
            .fold(Point3::new(0.0, 0.0, 0.0), |s, q| s + q)
            * (1.0 / n)
    };
    let span = (b - a).length();
    if span <= tol {
        let centre = middle(a);
        let radius = room(centre);
        return (radius > 0.0 && (radius - r).abs() <= tol)
            .then_some(Filled::Ball { centre, radius });
    }
    // every point on the line through the two farthest
    let u = (b - a) * (1.0 / span);
    let on_line = points.iter().all(|&p| {
        let w = p - a;
        (w - u * w.dot(u)).length() <= tol
    });
    if !on_line {
        return None;
    }
    // the radius at the segment's middle, where no end face is near: the limit's across it;
    // and each end where the ball of that radius touches the end faces
    let mid = (middle(a) + middle(b)) * 0.5;
    let radius = room(mid);
    let mut ends = [None::<f64>, None::<f64>];
    for q in planes {
        let along = q.n.dot(u);
        if along.abs() <= 1e-9 {
            continue;
        }
        let s = (q.d - q.n.dot(mid) - radius) / along;
        let slot = usize::from(along > 0.0);
        if let Some(end) = ends.get_mut(slot) {
            *end = Some(match *end {
                None => s,
                Some(e) if along > 0.0 => e.min(s),
                Some(e) => e.max(s),
            });
        }
    }
    let [Some(s0), Some(s1)] = ends else {
        return None;
    };
    let ends = [mid + u * s0, mid + u * s1];
    (radius > 0.0 && (radius - r).abs() <= tol && s1 - s0 > tol)
        .then_some(Filled::Capsule { ends, radius })
}

/// One piece of a meridian to turn about an axis ([`capsule_meridian`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MeridianPiece {
    /// From `start` to `end`.
    Line {
        /// Its start.
        start: Point3,
        /// Its end.
        end: Point3,
    },
    /// Counter-clockwise about the unit `axis` from angle `start` to `end`, angle 0 along the
    /// unit `reference`.
    Arc {
        /// Its centre.
        center: Point3,
        /// The axis it turns about.
        axis: Point3,
        /// The direction of angle 0.
        reference: Point3,
        /// Its radius.
        radius: f64,
        /// The start angle, radians.
        start: f64,
        /// The end angle, radians.
        end: f64,
    },
}

/// A closed meridian and the axis it is turned a whole turn about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turned {
    /// A point of the axis.
    pub origin: Point3,
    /// The unit axis.
    pub axis: Point3,
    /// The meridian, head to tail.
    pub meridian: [MeridianPiece; 4],
}

/// The capsule of `radius` about the segment between `ends` as a meridian turned about the
/// segment: the half ball at the far end from its pole to the side, the side back, the half
/// ball at the near end from the side to its pole, and the axis between the poles. Each arc
/// turns counter-clockwise about the profile plane's normal, angle 0 along the axis, a quarter
/// turn at the side. `None` for ends that coincide or a radius not positive.
#[must_use]
pub fn capsule_meridian(ends: [Point3; 2], radius: f64) -> Option<Turned> {
    use std::f64::consts::{FRAC_PI_2, PI};
    let [a, b] = ends;
    let span = (b - a).length();
    if !(span > 0.0 && radius > 0.0) {
        return None;
    }
    let axis = (b - a) * (1.0 / span);
    let pick = if axis.x.abs() < 0.9 {
        Point3::new(1.0, 0.0, 0.0)
    } else {
        Point3::new(0.0, 1.0, 0.0)
    };
    let side = axis.cross(pick);
    let side = side * (1.0 / side.length());
    let normal = axis.cross(side);
    Some(Turned {
        origin: a,
        axis,
        meridian: [
            MeridianPiece::Arc {
                center: b,
                axis: normal,
                reference: axis,
                radius,
                start: 0.0,
                end: FRAC_PI_2,
            },
            MeridianPiece::Line {
                start: b + side * radius,
                end: a + side * radius,
            },
            MeridianPiece::Arc {
                center: a,
                axis: normal,
                reference: axis,
                radius,
                start: FRAC_PI_2,
                end: PI,
            },
            MeridianPiece::Line {
                start: a - axis * radius,
                end: b + axis * radius,
            },
        ],
    })
}

/// What rounding the edges `picked` of `b` at the radius `r` leaves, where the ball fills the
/// part across ([`Filled`], the module doc). `None` where they are not such rounds: an edge of
/// the body not picked, an edge concave, a face not a plane, or the part's offset by `r` not a
/// point or a segment (a solid, a polygon, or none).
///
/// # Errors
/// Those of the topology lookups, the convexity test and the faces' planes.
pub fn plan(k: &Kernel, b: &mut Brep, picked: &[EdgeId], r: f64) -> Result<Option<Filled>> {
    if !(r > 0.0 && r.is_finite()) {
        return Ok(None);
    }
    let all = b.edge_list().to_vec();
    if picked.len() != all.len() || all.iter().any(|e| !picked.contains(e)) {
        return Ok(None);
    }
    let mut tol: f64 = 0.0;
    for &e in &all {
        if is_concave_edge(k, b, e)? {
            return Ok(None);
        }
        tol = tol.max(edge::tolerance(b, e)?);
    }
    let mut planes = Vec::new();
    for f in b.face_list().to_vec() {
        let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
            return Ok(None);
        };
        if !surface.is_planar(k, crate::math::EFF_ZERO)?.is_planar {
            return Ok(None);
        }
        let (at, n) = outward_plane(k, b, f)?;
        planes.push(Plane { n, d: n.dot(at) });
    }
    Ok(filled(&planes, r, tol))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_planes(size: [f64; 3]) -> Vec<Plane> {
        let axes = [
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(0.0, 0.0, 1.0),
        ];
        let mut out = Vec::new();
        for (n, s) in axes.into_iter().zip(size) {
            out.push(Plane { n, d: s });
            out.push(Plane {
                n: n * -1.0,
                d: 0.0,
            });
        }
        out
    }

    #[test]
    fn a_cube_at_half_its_side_is_a_ball_and_a_bar_a_capsule() {
        let tol = 1e-5;
        for r in [3.0, 3.0 * (1.0 + 1e-9), 3.0 * (1.0 - 1e-9)] {
            match filled(&box_planes([6.0, 6.0, 6.0]), r, tol) {
                Some(Filled::Ball { centre, radius }) => {
                    assert!((centre - Point3::new(3.0, 3.0, 3.0)).length() < 1e-8);
                    assert!((radius - 3.0).abs() < 1e-8, "{radius}");
                }
                other => panic!("cube at {r}: {other:?}"),
            }
            match filled(&box_planes([6.0, 6.0, 40.0]), r, tol) {
                Some(Filled::Capsule { ends, radius }) => {
                    let l = (ends[1] - ends[0]).length();
                    assert!((l - 34.0).abs() < 1e-8, "{ends:?}");
                    assert!((radius - 3.0).abs() < 1e-8, "{radius}");
                }
                other => panic!("bar at {r}: {other:?}"),
            }
        }
        // a plate's offset is a polygon (the sessions' full round), a block's a solid, and past
        // the limit there is none
        assert_eq!(filled(&box_planes([40.0, 30.0, 6.0]), 3.0, tol), None);
        assert_eq!(filled(&box_planes([40.0, 30.0, 20.0]), 3.0, tol), None);
        assert_eq!(filled(&box_planes([6.0, 6.0, 6.0]), 3.01, tol), None);
    }
}
