//! Portable controls for compatible homogeneous Coons blending and quad-cap fill charts. The Coons
//! blend, its tensor basis, the fairing weight and the linkage jets moved to solidcore-nurbs
//! (`solidcore_nurbs::form_fill`), which these paths re-export.
use solidcore::geom::form_fill as kernel;

pub mod linkage;
pub mod quad_cap;
pub mod rechart;
pub mod regularity;

#[doc = "moved to solidcore-nurbs"]
pub use solidcore_nurbs::form_fill::basis::TensorBasis;
pub use solidcore_nurbs::form_fill::patch_boundary;
#[doc = "moved to solidcore-nurbs"]
pub use solidcore_nurbs::form_fill::{coons, guide_regularization, CoonsNet};

pub use kernel::rechart::Tensor;

/// Exact Duffy composition, preserving the directed rational boundary.
pub fn duffy_triangle(
    degree: [usize; 2],
    knots: [&[f64]; 2],
    controls: &[[f64; 4]],
    corners: [usize; 3],
) -> solidcore::Result<Tensor> {
    kernel::rechart::triangle(degree, knots, controls, corners)
}

/// Source chart parameters of an oriented triangle's corner identities.
pub fn triangle_parameters(
    domain: [[f64; 2]; 2],
    corners: [usize; 3],
) -> solidcore::Result<[[f64; 2]; 3]> {
    kernel::rechart::triangle_parameters(domain, corners)
}
