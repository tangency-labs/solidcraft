//! Geometry foundation for SolidCraft: 2D/3D vectors, sketch planes, axis-aligned boxes,
//! triangle meshes with their measures (volume, area, centroid), and freeform surface maths
//! (B-spline basis and NURBS surfaces in [`bspline`], spline spaces and the operators that make
//! splines compatible in [`spline_space`], one-surface fills of closed loops in [`fill`],
//! surfaces through curve networks in [`network`], T-splines in [`tspline`]). Units are millimetres.
//!
//! This crate has no knowledge of sketches, documents or a modelling backend; every other crate
//! builds on it.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod arcfit;
mod ball;
pub mod blend;
pub mod brep;
pub mod bspline;
mod bvh;
pub mod catmull_rom;
pub mod cell;
pub mod compare;
pub mod dimension_gap;
pub mod drawing_arrange;
pub mod drawing_break;
pub mod drawing_detail;
pub mod drawing_sheet;
pub mod drawing_view;
pub mod env;
pub mod fill;
pub mod fill_general;
pub mod fill_iso;
pub mod fill_matched;
mod fill_solve;
pub mod gdt;
mod grid;
pub mod ids;
pub mod inertia;
pub mod linkage;
mod mesh;
pub mod mesh_distance;
pub mod paper;
pub mod pixel_grid;
pub mod plain_text;
pub mod revision;
pub mod section;
pub mod simplify;
pub mod spline_space;
pub mod stderr;
pub mod subdivision;
pub mod surface_texture;
pub mod table;
/// The plan evaluator and the display plan, solidcore-tess's (RFC 0003, items 1.1 and 1.8;
/// `solidcore_tess::eval`), under their old path. The B-spline basis and its limits are the
/// neutral `cad-nurbs` (the same functions the plan evaluator runs).
pub mod tess {
    pub use cad_nurbs::{MAX_EVAL_KNOTS, MAX_EVAL_POINTS, MAX_SPLINE_DEGREE, basis, basis_ders, span_of};
    use solidcore_tess::SurfaceJet as PlanSurfaceJet;
    pub use solidcore_tess::eval::uv;
    pub use solidcore_tess::nurbs_derivs;
    pub use solidcore_tess::{EvalCurve, EvalSurface, FacePlan, TessPlan};

    use cad_values::Vec3;

    /// The plan representation of a fitted, nonperiodic spline patch.
    pub fn nurbs_surface(surface: &crate::bspline::NurbsSurface) -> EvalSurface {
        EvalSurface::Nurbs {
            degree: surface.degree(),
            knots: surface.knots().clone(),
            count: surface.count(),
            ctrl: surface.homogeneous().iter().map(|p| [p.x, p.y, p.z, p.w]).collect(),
            closed: [false, false],
        }
    }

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

    /// A plan evaluated into SolidCraft's [`crate::Mesh`].
    pub trait EvaluateMesh {
        /// The plan's mesh ([`TessPlan::evaluate`]), as SolidCraft's mesh.
        fn evaluate_mesh(&self) -> crate::Mesh;
    }

    impl EvaluateMesh for TessPlan {
        fn evaluate_mesh(&self) -> crate::Mesh {
            self.evaluate().0
        }
    }
}
pub mod title_block;
pub mod tspline;

pub use arcfit::Loop2ArcFit;
pub use arcfit::MAX_FIT_PIECES;
pub use arcfit::Region2ArcFit;
pub use arcfit::Seg2ArcFit;
pub use ball::Ball;
pub use blend::hermite_bezier;
pub use bvh::Bvh;
pub use bvh::MeshIndex;
pub use bvh::MeshIndexWire;
pub use bvh::PointCloudIndex;
pub use grid::Grid;
pub use mesh::Aabb3;
pub use mesh::BoxedTriangle;
pub use mesh::InsideIndex;
pub use mesh::MassProperties;
pub use mesh::Mesh;
pub use mesh::MeshBufferLimits;
pub use mesh::MeshGeom;
pub use mesh::MeshMeasure;
pub use mesh::TANGENT_CHAIN;
pub use mesh::find_close_pair;
pub use mesh::weld_distance;
pub use solidcraft_math::Aabb2;
pub use solidcraft_math::ArcMap;
pub use solidcraft_math::Chain;
pub use solidcraft_math::Closed;
pub use solidcraft_math::Ends;
pub use solidcraft_math::Loop2Geom;
pub use solidcraft_math::MAX_DERIVATIVE_ORDER;
pub use solidcraft_math::Open;
pub use solidcraft_math::Path;
pub use solidcraft_math::Planar;
pub use solidcraft_math::PlaneGeom;
pub use solidcraft_math::Region2Geom;
pub use solidcraft_math::Ring;
pub use solidcraft_math::Seg2Geom;
pub use solidcraft_math::Similarity2;
pub use solidcraft_math::UnitVec3;
pub use solidcraft_math::Vec2Geom;
pub use solidcraft_math::Vec3Geom;
pub use solidcraft_math::bezier;
pub use solidcraft_math::regions_apart;

/// The geometry traits of the record's plain data ([`cad_values::Vec3`],
/// [`cad_values::Plane`], the profile types), in scope with `use solidcraft_geom::prelude::*`.
pub mod prelude {
    pub use crate::Loop2ArcFit as _;
    pub use crate::Loop2Geom as _;
    pub use crate::MeshGeom as _;
    pub use crate::PlaneGeom as _;
    pub use crate::Region2ArcFit as _;
    pub use crate::Region2Geom as _;
    pub use crate::Seg2ArcFit as _;
    pub use crate::Seg2Geom as _;
    pub use crate::Vec2Geom as _;
    pub use crate::Vec3Geom as _;
}

/// Geometric tolerance for coincidence tests (mm).
pub use solidcraft_math::EPS;
/// Linear tolerance used for "same point" decisions in modelling (mm).
pub const LINEAR_TOL: f64 = 1e-6;

/// `x` if finite, else `fallback`.
pub fn finite_or(x: f64, fallback: f64) -> f64 {
    if x.is_finite() { x } else { fallback }
}

#[cfg(test)]
mod tests;
