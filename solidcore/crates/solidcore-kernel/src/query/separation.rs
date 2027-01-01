//! Not upstream: the least distance two sets of planar faces can have, read off a plane between
//! them, which tells a closest-point search when it may stop.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`least_distance`] | none |
//!
//! Between two parallel faces lying over one another every vertex and edge of the one is as near
//! the other as every other, so no box tells a pair that ties with the best answer from one that
//! beats it, and the search solves them all (#40486). A separating direction does tell: for a unit
//! vector `n`, points `a` and `b` are at least `n·a - n·b` apart, so two sets whose extents
//! along `n` leave a gap are nowhere nearer than the gap (Ericson, *Real-Time Collision
//! Detection*, §4.4.1 and §5.2.1). The extents are those of points whose convex hull holds each
//! set: its surfaces' ([`surface_cell_hull`]), its edges'
//! ([`Curve::piece_hull_points`](crate::curve::curve::Curve::piece_hull_points)) and its vertices,
//! each widened by the error its coordinates and the products may carry.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::blend::fillet_overflow::plane_of;
use crate::geom::tol::ZONE_TOL_3D;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::nurbs::math::gamma;
use crate::topology::brep::validation::surface_cell_hull;
use crate::topology::face::{p2 as face, p4 as face_members};
use crate::topology::{edge, vertex, Brep, FaceId};
use crate::Result;

/// The rounded operations of one product `n·p` and of the gap taken from two of them.
const OPERATIONS: usize = 8;

/// How far some points reach along a direction, and the most any of the reaches may be off by.
struct Reach {
    lo: f64,
    hi: f64,
    error: f64,
}

impl Reach {
    fn add(&mut self, n: Vec3, p: Point3, coordinate_error: f64) {
        let size = n.x.abs() * p.x.abs() + n.y.abs() * p.y.abs() + n.z.abs() * p.z.abs();
        let error =
            gamma(OPERATIONS) * size + coordinate_error * (n.x.abs() + n.y.abs() + n.z.abs());
        let at = n.x * p.x + n.y * p.y + n.z * p.z;
        self.lo = self.lo.min(at - error);
        self.hi = self.hi.max(at + error);
        // (a NaN, which `min` and `max` drop, leaves an error that proves nothing)
        self.error = if at.is_finite() && error.is_finite() {
            self.error.max(error)
        } else {
            f64::INFINITY
        };
    }
}

/// How far `faces`, with their edges and vertices, reach along `n`; `None` when a surface or an
/// edge has no certain hull.
fn reach(k: &Kernel, brep: &Brep, faces: &[FaceId], n: Vec3) -> Result<Option<Reach>> {
    let mut out = Reach {
        lo: f64::INFINITY,
        hi: f64::NEG_INFINITY,
        error: 0.0,
    };
    for &f in faces {
        let Some(surface) = face::surface(brep, f)? else {
            return Ok(None);
        };
        let Some((rows, error)) = surface_cell_hull(k, surface, &face::uv_domain(brep, f)?)? else {
            return Ok(None);
        };
        for p in rows.into_iter().flatten() {
            out.add(n, p, error);
        }
        for e in face_members::edges(brep, f, None, false, None)? {
            let hull = match edge::curve(brep, e)? {
                Some(curve) => curve.piece_hull_points(&edge::interval(brep, e)?),
                None => None,
            };
            let Some(hull) = hull else {
                return Ok(None);
            };
            for (p, error) in hull {
                out.add(n, p, error);
            }
        }
        for v in face_members::vertices(brep, f, None, false, None)? {
            out.add(n, vertex::point(brep, v)?, 0.0);
        }
    }
    Ok(Some(out))
}

/// A distance that no pair of points of `first` and `second` (faces with their edges and
/// vertices) is nearer than by more than rounding: a search that has found one no longer than it
/// is done. `None` when a face is not planar, no gap shows along the first face's normal, or
/// rounding could hide more than the search's own tolerance.
///
/// # Errors
/// Those of reading the faces.
pub(crate) fn least_distance(
    k: &Kernel,
    brep: &Brep,
    first: &[FaceId],
    second: &[FaceId],
) -> Result<Option<f64>> {
    let mut normal = None;
    for &f in first.iter().chain(second) {
        let plane = match face::surface(brep, f)? {
            Some(surface) => plane_of(k, surface)?,
            None => None,
        };
        let Some((_, n)) = plane else {
            return Ok(None);
        };
        normal.get_or_insert(n);
    }
    let Some(n) = normal else {
        return Ok(None);
    };
    let Some(a) = reach(k, brep, first, n)? else {
        return Ok(None);
    };
    let Some(b) = reach(k, brep, second, n)? else {
        return Ok(None);
    };
    let gap = (b.lo - a.hi).max(a.lo - b.hi);
    // The extents were widened by the errors: what they may hide between them, twice.
    let slack = EFF_ZERO + 4.0 * a.error.max(b.error);
    Ok((gap > 0.0 && gap.is_finite() && slack <= ZONE_TOL_3D).then_some(gap + slack))
}
