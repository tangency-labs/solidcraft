//! Exact spline restrictions over borrowed homogeneous record data: moved to solidcore-nurbs
//! (`solidcore_nurbs::parameter_line`), which this path re-exports.
#[doc = "moved to solidcore-nurbs"]
pub use solidcore_nurbs::parameter_line::{
    basis_bezier, extract, restrict_row, split_basis, Error,
};
