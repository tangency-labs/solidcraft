//! The free edges of a body, those on the boundary of one face only, and whether a point of its
//! faces is on one: where an open body ends beside a point. Read from the edges' exact curves
//! ([`closest_point`]), never a mesh.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`FreeEdges`] | (none) |
//!
//! Deviations: no upstream counterpart.

use crate::geom::extent3d::Extent3d;
use crate::query::api_queries::edge_bounding_box;
use crate::query::edge::closest_point;
use crate::topology::edgeuse::p1::edge_is_lamina;
use crate::{Brep, EdgeId, Kernel, Point3, Result};

/// The free edges of a body with their boxes, for the many points one call asks about.
#[derive(Debug, Clone)]
pub struct FreeEdges(Vec<(EdgeId, Extent3d)>);

impl FreeEdges {
    /// The free edges among `edges` of `b`.
    ///
    /// # Errors
    ///
    /// [`crate::SolidError::NotFound`] for a dangling id, and those of an edge's bounding box.
    pub fn of(k: &Kernel, b: &Brep, edges: &[EdgeId]) -> Result<Self> {
        let mut free = Vec::new();
        for &e in edges {
            if edge_is_lamina(b, e)? {
                free.push((e, edge_bounding_box(k, b, e, false)?));
            }
        }
        Ok(FreeEdges(free))
    }

    /// Whether there is none, as in a closed body.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `point`, a point of the faces, is on a free edge within `tol`. An edge without a
    /// closest point to it is not one it is on.
    ///
    /// # Errors
    ///
    /// Those of [`closest_point`]: a solve that is stopped or refused says nothing of the point.
    pub fn hold(&self, k: &Kernel, b: &Brep, point: Point3, tol: f64) -> Result<bool> {
        for (e, reach) in &self.0 {
            if !reach.contains_point(point, tol) {
                continue;
            }
            if closest_point(k, b, *e, point)?.is_some_and(|c| c.distance <= tol) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::surface::surface::Surface;
    use crate::topology::brep::p1::edges as brep_edges;
    use crate::topology::brep::sheet::sheet_on;

    /// The twisted patch `z = x y / 4` over a square of side 4 ends at its four straight sides:
    /// their points are on a free edge, one 0.01 inside is within 0.02 of one and not within
    /// 0.001, and the middle, though inside every box round the patch, is on none.
    #[test]
    fn a_sheet_ends_at_its_sides() {
        let mut k = Kernel::default();
        let patch = BSplineSurface::create_bilinear_surface(
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(4.0, 0.0, 0.0),
            Point3::new(0.0, 4.0, 0.0),
            Point3::new(4.0, 4.0, 4.0),
        )
        .unwrap();
        let (b, _) = sheet_on(&mut k, Surface::from(patch), 1e-6).unwrap();
        let edges = brep_edges(&b, None).unwrap();
        let free = FreeEdges::of(&k, &b, &edges).unwrap();
        assert!(!free.is_empty());
        let at = |x: f64, y: f64| Point3::new(x, y, x * y / 4.0);
        let on = |x: f64, y: f64, tol: f64| free.hold(&k, &b, at(x, y), tol).unwrap();
        for (x, y) in [(1.0, 0.0), (4.0, 3.0), (2.5, 4.0), (0.0, 0.5), (4.0, 4.0)] {
            assert!(on(x, y, 1e-6), "({x}, {y})");
        }
        assert!(on(2.0, 0.01, 0.02) && !on(2.0, 0.01, 0.001));
        assert!(!on(2.0, 2.0, 0.02));
        assert!(FreeEdges::of(&k, &b, &[]).unwrap().is_empty());
        // Stopped, the solve says nothing of the point: not that it is on no free edge.
        let none = crate::geom::context::ProofWork::new(0);
        k.context.set_proof_work(Some(none));
        let e = free.hold(&k, &b, at(1.0, 0.0), 1e-6).unwrap_err();
        assert!(matches!(e, crate::SolidError::OutOfFuel { .. }), "{e:?}");
    }
}
