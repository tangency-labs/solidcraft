//! The router's evaluation of a record surface at a parameter
//! ([`solidcraft_kernel_api::Queries::surface_at`]), as `solidcraft_kernel::evaluate`: a feature
//! that builds faces on a surface's form reads its points here, in every build. A curve's points
//! are [`crate::curves::curve_at`]. A display plan's mesh is [`plan_mesh`].
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::Queries;
pub use solidcraft_kernel_api::query::QueryRefused;
use solidcraft_kernel_api::record::Vec3;
use solidcraft_kernel_api::record::brep::Surface;
use solidcraft_kernel_api::{Mesh, OpKind, TessPlan};

#[cfg(not(feature = "solidcore"))]
use crate::KernelError;
#[cfg(not(feature = "solidcore"))]
use crate::stub::NO_KERNEL;
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The point of `surface` at the parameters `uv`; `None` where it has none there (see
/// [`solidcraft_kernel_api::Queries::surface_at`]).
///
/// # Errors
/// [`QueryRefused`]: a record the kernel cannot evaluate; always in the stub build.
pub fn surface_at(surface: &Surface, uv: [f64; 2]) -> Result<Option<Vec3>, QueryRefused> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.surface_at(surface, uv),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(QueryRefused(NO_KERNEL.into())),
    }
}

/// The mesh of a display plan (`TessPlan`, plain data a body's `mesh_plan` made), evaluated as the
/// plan it was made from, so it is the mesh that body gives at that tolerance.
///
/// # Errors
/// [`crate::KernelError::Failed`]: no kernel evaluates it; always in the stub build.
pub fn plan_mesh(plan: &TessPlan) -> crate::Result<Mesh> {
    match which(OpKind::Tessellate) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            use solidcraft_kernel_solidcore::services::tess::EvaluateMesh as _;
            Ok(plan.evaluate_mesh())
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(KernelError::Failed(format!("evaluating a display plan: {NO_KERNEL}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// solidcore evaluates a body's plan into the mesh its own evaluator gives, triangle for
    /// triangle.
    #[cfg(feature = "solidcore")]
    #[test]
    fn the_shipped_kernel_evaluates_a_plan() {
        use solidcraft_kernel_api::MeshTolerance;
        use solidcraft_kernel_solidcore::services::tess::EvaluateMesh as _;
        let body = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let plan = body.mesh_plan(&MeshTolerance::chord(0.1)).unwrap();
        let mesh = plan_mesh(&plan).unwrap();
        assert!(!mesh.triangles.is_empty());
        let want = plan.evaluate_mesh();
        assert_eq!((&mesh.positions, &mesh.normals, &mesh.triangles), (&want.positions, &want.normals, &want.triangles));
    }

    /// The stub build has no kernel to evaluate a plan, so it refuses rather than answer.
    #[cfg(not(feature = "solidcore"))]
    #[test]
    fn the_stub_refuses_a_plan() {
        let refused = plan_mesh(&TessPlan::default()).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused.contains("display plan") && refused.contains(NO_KERNEL), "{refused}");
    }
}
