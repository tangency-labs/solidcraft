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
pub mod step_text;
pub mod surface_texture;
pub mod table;
/// The kernel services' Form maths (cages, stencils, Match, pipes, guide curves), for
/// `solidcraft-feature-forms`, which sits beside the kernel adapter and takes kernel services only
/// through geom. Each module goes as its maths moves out of solidcore into that crate
/// (docs/design/kernel-layer.md §12).
pub mod form_services {
    pub use solidcraft_kernel_services::{form_cage, form_curves, form_match, form_pipe, form_subdivision};
}
/// The plan evaluator and the display plan, solidcore-tess's (RFC 0003, items 1.1 and 1.8;
/// `solidcore_tess::eval`), under their old path: the kernel services' plan glue
/// (`solidcraft_kernel_services::plan_glue`, docs/design/kernel-layer.md §12 step 6).
pub mod tess {
    pub use solidcraft_kernel_services::plan_glue::*;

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
/// Deterministic transcendental maths (the same bits on every machine), for app code such as
/// the script runtime's `sin` and `cos`.
pub use cad_geom::det;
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
