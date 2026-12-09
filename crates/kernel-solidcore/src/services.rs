//! The solidcore services that stay outside the kernel interface's families (the router's), and
//! the midsurface helpers that are still on their way into one:
//!
//! - `constraint`, an exception by decision: the sketch solver's forward-mode dual numbers and the
//!   residuals it evaluates on every iteration, generic over the number type. A copy in the
//!   interface would be a second implementation of one job; they move when the solver's residuals
//!   move into solidcore.
//! - `tess`, the display-format exception: the display plan and meshes
//!   (`docs/design/kernel-layer.md` §10 and §13, question 2).
//! - `p21`, the bounded ISO 10303-21 text parser used by exchange readers.
//! - `Error`, `face_pair`, `mid_joint` and `mid_sheet`: the midsurface feature's helpers, until a
//!   Midsurface family takes them.
//!
//! They read records and data; none makes a body, so none is routed (§2). The rest of SolidCraft
//! takes them from here, never from solidcore's crates directly: this crate is solidcore's adapter,
//! and `cargo xtask layers` keeps the other crates off solidcore. Grouped as `solidcore-ops` groups
//! them, under the same module names, so a call keeps its path below `services`.

pub mod form_affine;

pub use solidcore_ops::Error;
pub use solidcore_ops::constraint;
pub use solidcore_ops::face_pair;
/// Source facets and swept profile descriptors, before the importer asks a backend to build bodies.
pub use solidcore_ops::faceted_exchange;
pub use solidcore_ops::form_guide_curves;
pub use solidcore_ops::form_transform;
pub use solidcore_ops::mesh_edit;
pub use solidcore_ops::mid_joint;
pub use solidcore_ops::mid_sheet;
pub use solidcore_ops::morph;
pub use solidcore_record::step::p21;

pub use solidcore_ops::ray_spline;
pub use solidcore_ops::ray_tensor;
/// Bounded ray proofs against a record's faces (forms picking).
pub use solidcore_tess::ray;
/// The record's geometry evaluated: curve and surface evaluation, exact NURBS forms, normal sections.
pub use solidcraft_kernel_services::brep;
pub use solidcraft_kernel_services::form_cage;
pub use solidcraft_kernel_services::form_curves;
pub use solidcraft_kernel_services::form_fill;
pub use solidcraft_kernel_services::form_match;
pub use solidcraft_kernel_services::form_pipe;
pub use solidcraft_kernel_services::form_subdivision;
pub use solidcraft_kernel_services::forms_view_queries;
pub use solidcraft_kernel_services::ordered_solve;

pub use crate::placement::Rigid;

/// The display plan and meshes (`solidcore-tess`).
pub mod tess {
    pub use solidcore_tess::EvalCurve;
    pub use solidcore_tess::EvalSurface;
    pub use solidcore_tess::FacePlan;
    pub use solidcore_tess::Mesh;
    pub use solidcore_tess::PoleNode;
    pub use solidcore_tess::PoleRule;
    pub use solidcore_tess::TessPlan;
    pub use solidcore_tess::mesh;
    pub use solidcore_tess::plan;
    pub use solidcore_tess::simplify;
    /// The plan evaluator's glue in SolidCraft's values: a plan's mesh ([`EvaluateMesh`]), and the
    /// evaluator's vectors and partials as `cad_values`' (the kernel services' `plan_glue`).
    pub use solidcraft_kernel_services::plan_glue::{EvaluateMesh, from_kernel, from_kernel3, partials, to_kernel};
}
