//! A span of a railed loft between two sections in parallel planes: which way it advances, and
//! whether its stations fold back through one another on the way.
//!
//! A station turned about the loft's direction ([`super::move_rail_station`]) stays in its plane
//! only where that direction is the planes' normal. Where the sections' middles move sideways it
//! leans from the normal and the turn tips the station out of its plane, at worst through the
//! stations and the section beside it. Turned about the normal instead, a station stays in the
//! plane through its rails' points.

use super::plain_of;
use crate::error::Result;
use crate::math::{Point3, Vec3};
use crate::sweep::loft_sections::runs::SectionCurve;

/// Points of each curve at which two neighbouring stations are compared, evenly over its
/// parameter range.
const SAMPLES: u32 = 96;

/// The unit normal along which a span advances from one section's plane to the next's, each a
/// point of the plane and its unit normal. `None` where the two are not parallel (the normals
/// within `1e-9` of each other, facing the same way) or are one plane (within `tol`).
#[must_use]
pub fn span_normal(from: (Point3, Vec3), to: (Point3, Vec3), tol: f64) -> Option<Vec3> {
    let ((p0, n0), (p1, n1)) = (from, to);
    if n0.cross(n1).length() > 1e-9 || n0.dot(n1) <= 0.0 {
        return None;
    }
    let advance = (p1 - p0).dot(n0);
    if advance > tol {
        Some(n0)
    } else if advance < -tol {
        Some(n0 * -1.0)
    } else {
        None
    }
}

/// Whether `rows` (a span's first section, its stations in order and its last section, the k-th
/// curves of all on one parameter range) go back along `normal` anywhere: a point of a row lies
/// more than `tol` behind the same point of the row before it.
///
/// # Errors
///
/// `InvalidInput` for a curve that is not valid.
pub fn folds_back(rows: &[Vec<SectionCurve>], normal: Vec3, tol: f64) -> Result<bool> {
    for pair in rows.windows(2) {
        let [before, after] = pair else {
            continue;
        };
        for (a, b) in before.iter().zip(after) {
            let (a, b) = (plain_of(a)?, plain_of(b)?);
            let (na, nb) = (a.nurb()?, b.nurb()?);
            for i in 0..=SAMPLES {
                let f = f64::from(i) / f64::from(SAMPLES);
                if (b.point_at(&nb, f)? - a.point_at(&na, f)?).dot(normal) < -tol {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_span_advances_along_parallel_planes_only() {
        let (o, up) = (Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let above = Point3::new(30.0, 0.0, 2.0);
        let below = Point3::new(30.0, 0.0, -2.0);
        assert_eq!(span_normal((o, up), (above, up), 0.01), Some(up));
        assert_eq!(span_normal((o, up), (below, up), 0.01), Some(up * -1.0));
        // A bend's sections, a quarter turn apart, and two sections drawn on one plane.
        let side = Vec3::new(1.0, 0.0, 0.0);
        assert_eq!(span_normal((o, up), (above, side), 0.01), None);
        assert_eq!(
            span_normal((o, up), (Point3::new(30.0, 0.0, 0.0), up), 0.01),
            None
        );
    }
}
