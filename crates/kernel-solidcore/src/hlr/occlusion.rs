//! Which parts of a view's edges the exact faces hide: solidcore's
//! ([`solidcore_ops::hlr::occlusion`]), in kernel-api's values.

use super::{HlrError, Placement, Prepared, error, kernel_placement};
use solidcore_ops::hlr::occlusion as k;
use solidcore_record::Vec3;

pub use solidcraft_kernel_api::hlr::occlusion::{EdgePieces, Eye};

/// The faces of a view that can hide its edges ([`k::Occluders`]).
pub struct Occluders<'a>(k::Occluders<'a>);

impl<'a> Occluders<'a> {
    /// The faces of the placements `occludes` marks hide edges; every placement can be asked
    /// about. Placements must be rigid ([`super::rigid`]).
    ///
    /// # Errors
    /// The kernel's refusal: an invalid placement, cancelled.
    pub fn new(defs: &[&'a Prepared], scene: &[Placement], occludes: &[bool], cancel: &dyn Fn() -> bool) -> Result<Self, HlrError> {
        let scene: Vec<_> = scene.iter().map(kernel_placement).collect();
        k::Occluders::new(defs, &scene, occludes, cancel).map(Occluders).map_err(error)
    }

    /// The parameter range of an edge's curve.
    #[must_use]
    pub fn edge_domain(&self, placement: usize, edge: usize) -> Option<[f64; 2]> {
        self.0.edge_domain(placement, edge)
    }

    /// Points along an edge's parameter range `r` in world coordinates, no chord between
    /// neighbours farther than `tol(point)` from the curve at its middle, each with its parameter.
    #[must_use]
    pub fn edge_points(&self, placement: usize, edge: usize, r: [f64; 2], tol: &dyn Fn(Vec3) -> f64) -> Vec<(f64, Vec3)> {
        self.0.edge_points(placement, edge, r, tol)
    }

    /// The unit normals (world, either side) of the first two faces an edge bounds, at its
    /// parameter `t`; a zero vector for a face it has not or whose surface does not evaluate there.
    #[must_use]
    pub fn edge_normals(&self, placement: usize, edge: usize, t: f64) -> [Vec3; 2] {
        self.0.edge_normals(placement, edge, t)
    }

    /// The visible and hidden stretches of edge `edge` of placement `placement` seen from `eye`,
    /// sampled at most `spacing(point)` apart (mm, world).
    ///
    /// # Errors
    /// The kernel's refusal: an invalid placement, edge or eye, cancelled.
    pub fn edge_pieces(
        &self,
        placement: usize,
        edge: usize,
        eye: Eye,
        spacing: &dyn Fn(Vec3) -> f64,
        cancel: &dyn Fn() -> bool,
    ) -> Result<EdgePieces, HlrError> {
        let eye = match eye {
            Eye::Along(d) => k::Eye::Along(d),
            Eye::At(p) => k::Eye::At(p),
        };
        let p = self.0.edge_pieces(placement, edge, eye, spacing, cancel).map_err(error)?;
        Ok(EdgePieces { visible: p.visible, hidden: p.hidden, rays: p.rays, covered: p.covered, tests: p.tests, spline_tests: p.spline_tests })
    }
}
