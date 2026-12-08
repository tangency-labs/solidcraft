//! The plan evaluator's glue in SolidCraft's values: solidcore-tess's evaluator forms and B-spline
//! limits, and its vectors, jets and partials converted to `cad_values` (moved from
//! solidcraft-geom's `tess` module, docs/design/kernel-layer.md §12 step 6; geom re-exports it
//! under its old path).
/// The display plan as the application holds it: plain data
/// ([`cad_mesh::TessPlan`]), evaluated by solidcore-tess ([`EvaluateMesh`]).
pub use cad_mesh::TessPlan;
use solidcore_tess::SurfaceJet as PlanSurfaceJet;
pub use solidcore_tess::eval::{MAX_EVAL_KNOTS, MAX_EVAL_POINTS, MAX_SPLINE_DEGREE, basis, basis_ders, span_of, uv};
pub use solidcore_tess::nurbs_derivs;
pub use solidcore_tess::{EvalCurve, EvalSurface, FacePlan};

use cad_values::Vec3;

/// A surface differential in record coordinates.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceJet {
    pub point: Vec3,
    pub du: Vec3,
    pub dv: Vec3,
    pub duu: Vec3,
    pub duv: Vec3,
    pub dvv: Vec3,
}

impl SurfaceJet {
    pub fn from_kernel(jet: PlanSurfaceJet) -> Self {
        Self {
            point: from_kernel(jet.point),
            du: from_kernel(jet.du),
            dv: from_kernel(jet.dv),
            duu: from_kernel(jet.duu),
            duv: from_kernel(jet.duv),
            dvv: from_kernel(jet.dvv),
        }
    }

    fn to_kernel(self) -> PlanSurfaceJet {
        PlanSurfaceJet {
            point: to_kernel(self.point),
            du: to_kernel(self.du),
            dv: to_kernel(self.dv),
            duu: to_kernel(self.duu),
            duv: to_kernel(self.duv),
            dvv: to_kernel(self.dvv),
        }
    }

    pub fn normal(&self) -> Option<Vec3> {
        self.to_kernel().normal().map(from_kernel)
    }

    /// Normal curvature for two tangent directions on this surface.
    pub fn curvature(&self, a: Vec3, b: Vec3) -> Option<f64> {
        self.to_kernel().curvature(to_kernel(a), to_kernel(b))
    }
}

/// A vector of SolidCraft's as the kernel's.
pub fn to_kernel(v: Vec3) -> solidcore_tess::eval::Vec3 {
    solidcore_tess::eval::Vec3::new(v.x, v.y, v.z)
}

/// A vector of the kernel's as SolidCraft's.
pub fn from_kernel(v: solidcore_tess::eval::Vec3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

/// A point and two derivatives of the kernel's as SolidCraft's.
pub fn from_kernel3((a, b, c): (solidcore_tess::eval::Vec3, solidcore_tess::eval::Vec3, solidcore_tess::eval::Vec3)) -> (Vec3, Vec3, Vec3) {
    (from_kernel(a), from_kernel(b), from_kernel(c))
}

/// The kernel's partial derivatives ([`solidcore_tess::eval::partials`]) in SolidCraft's
/// vectors.
pub mod partials {
    use cad_values::Vec3;
    pub use solidcore_tess::eval::partials::MAX_PARTIAL_ORDER;
    pub use solidcore_tess::eval::partials::orders;
    pub use solidcore_tess::eval::partials::trig_derivative;

    /// A surface's partial derivatives at a point: `d[i][j]` is `∂^(i+j) S / ∂u^i ∂v^j`, filled
    /// for `i + j ≤` [`MAX_PARTIAL_ORDER`] and zero past it.
    pub type Partials = [[Vec3; MAX_PARTIAL_ORDER + 1]; MAX_PARTIAL_ORDER + 1];

    /// A table of partials from `f(i, j)`; `None` when one is missing or not finite.
    pub fn tabulate(mut f: impl FnMut(usize, usize) -> Option<Vec3>) -> Option<Partials> {
        let mut d = [[Vec3::ZERO; MAX_PARTIAL_ORDER + 1]; MAX_PARTIAL_ORDER + 1];
        for (i, j) in orders() {
            let x = f(i, j).filter(|x| x.is_finite())?;
            *d.get_mut(i)?.get_mut(j)? = x;
        }
        Some(d)
    }

    /// The kernel's table in SolidCraft's vectors.
    pub fn from_kernel(d: solidcore_tess::eval::partials::Partials) -> Partials {
        d.map(|row| row.map(super::from_kernel))
    }
}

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

/// Plain data is evaluated as the plan it copies ([`solidcore_tess::TessPlan::from_data`]
/// copies every value as it is), so the mesh is the same.
impl EvaluateMesh for TessPlan {
    fn evaluate_mesh(&self) -> solidcore_tess::Mesh {
        solidcore_tess::TessPlan::from_data(self).evaluate().0
    }
}
