//! How far a face's centre on its mesh ([`Body::mesh_face_centres`]) can lie from its exact one,
//! so a caller that only puts such centres in order need not mesh the body when the order is clear.

use crate::Body;
use crate::surface_kind::{FaceSurface, face_surface};
use solidcore_record::Vec3;
use solidcraft_geom::prelude::*;

/// How many times the bound worked out below is taken: it is for facets that follow the surface's
/// curvature, and a triangle leaning across it can stray further.
const MARGIN: f64 = 4.0;
/// The least share of a face's size its bound is taken as, for an edge or a face whose mesh
/// stopped at a node limit before it reached its chord.
const LEAST_SHARE: f64 = 0.02;

impl Body {
    /// For each of `faces`, its exact centroid and a radius around it that holds its centre on the
    /// mesh at chord `tol` ([`Body::mesh_face_centres`]). No mesh is made. `None` when one of them
    /// has no such radius: a mesh body, a free-form face, a face the kernel cannot measure, or one
    /// no larger than the chord can blur.
    ///
    /// A mesh within `tol` of the face moves each bit of area by at most `tol`, and changes the
    /// area itself in two places. At the boundary a chord cuts off at most `tol` times the
    /// boundary's length. Inside, a facet of sag `tol` across a radius `r` is short of its arc by
    /// `tol / 3r` of it. A centre moves by at most the face's size times the share of the area that
    /// changed.
    #[must_use]
    pub fn mesh_face_centre_balls(&self, faces: &[usize], tol: f64) -> Option<Vec<(Vec3, f64)>> {
        if self.is_mesh() {
            return None;
        }
        // The chord a mesh of this body is really made to (`solidcore_tess`'s `MeshTolerance::rules`).
        let tol = tol.max(self.size() * 1e-6);
        // The surfaces first: they cost nothing, and a free-form face ends it here.
        let surfaces: Vec<FaceSurface> =
            faces.iter().map(|&face| face_surface(self, face).filter(FaceSurface::well_formed)).collect::<Option<_>>()?;
        let boxes = self.face_boxes()?;
        faces
            .iter()
            .zip(surfaces)
            .map(|(&face, surface)| {
                let size = boxes.get(face)?.size().len();
                let (area, centre) = self.face_centroid(face).ok().flatten()?;
                let boundary: f64 = self
                    .face_edge_polylines(face)
                    .iter()
                    .flat_map(|points| points.windows(2))
                    .map(|w| w.first().zip(w.get(1)).map_or(0.0, |(a, b)| (*b - *a).len()))
                    .sum();
                let changed = tol * (boundary + bending(surface, area, size)? / 3.0) / area;
                let reach = (MARGIN * (tol + size * changed)).max(LEAST_SHARE * size);
                (reach.is_finite() && reach < 0.5 * size).then_some((centre, reach))
            })
            .collect()
    }
}

/// At most how much a face of `area` and `size` on `surface` bends: its two curvatures added up
/// over its area. `None` where that has no bound (a torus that meets itself).
fn bending(surface: FaceSurface, area: f64, size: f64) -> Option<f64> {
    Some(match surface {
        FaceSurface::Plane { .. } => 0.0,
        FaceSurface::Cylinder { radius, .. } => area / radius,
        FaceSurface::Sphere { radius, .. } => 2.0 * area / radius,
        // Once round at each place along its slant, however near the tip.
        FaceSurface::Cone { .. } => std::f64::consts::TAU * size,
        FaceSurface::Torus { major, minor, .. } if major > minor => area * (1.0 / minor + 1.0 / (major - minor)),
        FaceSurface::Torus { .. } => return None,
    })
}
