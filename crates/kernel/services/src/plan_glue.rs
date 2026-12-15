//! The plan evaluator's glue: solidcore-tess's evaluator forms, jets, partials and B-spline limits
//! (solidcore-nurbs' plan evaluator, on `cad_values::Vec3`, so nothing converts), and the display
//! plan evaluated into a mesh (moved from solidcraft-geom's `tess` module,
//! docs/design/kernel-layer.md §12 step 6).
/// The display plan as the application holds it: plain data
/// ([`cad_mesh::TessPlan`]), evaluated by solidcore-tess ([`EvaluateMesh`]).
pub use cad_mesh::TessPlan;
pub use solidcore_tess::eval::{MAX_EVAL_KNOTS, MAX_EVAL_POINTS, MAX_SPLINE_DEGREE, basis, basis_ders, partials, span_of, uv};
pub use solidcore_tess::nurbs_derivs;
pub use solidcore_tess::{EvalCurve, EvalSurface, FacePlan, SurfaceJet};

/// A plan evaluated into SolidCraft's `Mesh`.
pub trait EvaluateMesh {
    /// The plan's mesh ([`solidcore_tess::TessPlan::evaluate`]), as SolidCraft's mesh.
    fn evaluate_mesh(&self) -> solidcore_tess::Mesh;
}

impl EvaluateMesh for solidcore_tess::TessPlan {
    fn evaluate_mesh(&self) -> solidcore_tess::Mesh {
        self.evaluate().0
    }
}

/// Plain data is evaluated as the plan it was made from
/// ([`solidcore_tess::TessPlan::evaluate_data`]), so the mesh is the same.
impl EvaluateMesh for TessPlan {
    fn evaluate_mesh(&self) -> solidcore_tess::Mesh {
        solidcore_tess::TessPlan::evaluate_data(self).0
    }
}
