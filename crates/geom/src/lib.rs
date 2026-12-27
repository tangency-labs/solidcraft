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
pub mod bspline;
mod bvh;
pub mod catmull_rom;
pub mod cell;
pub mod compare;
pub mod date;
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
pub mod helix_hatch;
pub mod helix_mesh;
pub mod ids;
pub mod inertia;
mod knot_gather;
pub mod linkage;
pub mod measure;
mod mesh;
pub mod mesh_distance;
pub mod paper;
pub mod pixel_grid;
pub mod plain_text;
pub mod revision;
mod ring;
mod scx_values;
pub mod section;
pub mod simple_shape;
pub mod simplify;
pub mod spline_space;
pub mod stderr;
pub mod step_text;
pub mod surface_jet;
pub mod surface_texture;
pub mod table;
/// The kernel services' Form maths (cages, stencils, Match, pipes, guide curves), for
/// `solidcraft-feature-forms`, which sits beside the kernel adapter and takes kernel services only
/// through geom (docs/design/kernel-layer.md §12).
pub mod form_services {
    pub use solidcraft_kernel_services::form_pull::{form_clearance, pull as form_pull, unported};
    pub use solidcraft_kernel_services::{form_cage, form_curves, form_fit, form_match, form_pipe, form_subdivision};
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
pub use bvh::NearestBoxes;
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
pub use mesh::RayFrame;
pub use mesh::SurfacePatches;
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
pub use solidcraft_math::TextCorner;
pub use solidcraft_math::UnitVec3;
pub use solidcraft_math::Vec2Geom;
pub use solidcraft_math::Vec3Geom;
pub use solidcraft_math::bezier;
pub use solidcraft_math::chord_step;
pub use solidcraft_math::cubic_cleanup_corners;
pub use solidcraft_math::cubic_cleanup_corners_for_diagonal;
pub use solidcraft_math::cubic_widest_placement;
pub use solidcraft_math::regions_apart;

/// The geometry traits of the record's plain data ([`solidcraft_values::Vec3`],
/// [`solidcraft_values::Plane`], the profile types), in scope with `use solidcraft_geom::prelude::*`.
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
