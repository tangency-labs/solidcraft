//! The kernel router: SolidCraft's one door to a B-rep kernel (docs/design/kernel-layer.md §1).
//!
//! Every app crate calls the kernel through this crate's paths (`solidcraft_kernel::fillet`,
//! `solidcraft_kernel::Body`, ...). It names no kernel itself: solidcore's adapter, the kernel we
//! ship, is `crates/kernel-solidcore`, and the other kernels compiled in reach the app through the
//! kernel interface (`crates/kernel-api`) and the router's registration (`held_kernel`).
//!
//! The router's own parts live here: [`held_kernel`], the registration of the kernels compiled in;
//! [`which`], the kernel that runs each operation; and the families whose dispatch moved up
//! ([`affine`], [`assemble`], [`curves`], [`developables`], [`dxf`], exchange ([`step_string`],
//! [`step_brep_with_forms`]), [`form_maths`], [`hatch`], [`morph`], [`nets`], [`planar`],
//! [`points`], [`probe`], [`profiles`], [`projection`], [`query`], [`runtime`], [`sections`],
//! [`tessellate`], [`threads`]; the primitives, [`box_solid`] and its kind; the extrusions and
//! revolutions, [`extrude`], [`revolve`] and their kinds; the [`boolean`]; the fillets and
//! chamfers, [`fillet`], [`chamfer`] and their kinds; [`shell`], [`thicken`], [`offset_faces`],
//! [`transform_face`], [`draft`]; the splits and [`trim_keep`]; the sweeps, [`sweep`] and its
//! kinds, and the lofts, [`loft`] and its kinds; the sheets made from curves, [`extrude_sheet`] and
//! its kin; the model cache's [`decode_native_body`]; what a report says of the route,
//! [`kernel_route`] and its kin; the blends solidcore's adapter used to route part-way through,
//! [`fillet_g2`] and its kin), each
//! calling a kernel's adapter through the kernel interface. Every other item is still the
//! adapter's, re-exported under the path it always had (§12, step 10: the split moved the code and
//! changed no caller); an item defined here shadows the adapter's of the same name. The rest of the
//! dispatch moves up family by family.
//!
//! Some calls kernel-api has no method for yet are plain forwards to solidcore's adapter, whose
//! version stays the one implementation: the closest point on a body, [`point_closest`]; the cap
//! check after a split, [`splitface::has_cap_at`]; joining pieces, [`ops::join_pieces`]; the rigid
//! transform, [`transform`]; the offset of faces picked by index, [`surfaces::offset_faces`].
//!
//! solidcore comes with the `solidcore` feature, on by default. Without it (the stub build that
//! `cargo xtask kernel-stub` reads, §3 "The acceptance test") the router has no kernel: no
//! solidcore crate is in the build, [`which`] answers [`Which::Stub`], and only the registration
//! ([`held_kernel`]) is here, until the stub kernel answers the families too (§12 step 10d).
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

/// The application's error, kernel-api's, in every build: the stub build's refusals and caught
/// panics are it too (solidcore's adapter, re-exported below, names the same type).
#[cfg(not(feature = "solidcore"))]
pub use solidcraft_kernel_api::error::{KernelError, Result};
/// The record's history types and their builders, kernel-api's, as `solidcraft_kernel::history`
/// as in the solidcore build.
#[cfg(not(feature = "solidcore"))]
pub use solidcraft_kernel_api::history;
#[cfg(feature = "solidcore")]
pub use solidcraft_kernel_solidcore::*;
/// The stub build's bodies built face by face, as `solidcraft_kernel::assemble`.
#[cfg(not(feature = "solidcore"))]
pub use stub::assemble;
/// The stub build's bodies and the operations on them, under the names the solidcore build
/// re-exports from its adapter, each refused.
#[cfg(not(feature = "solidcore"))]
pub use stub::body::*;
/// The stub build's analytic surfaces of a record's faces, as `solidcraft_kernel::offset`.
#[cfg(not(feature = "solidcore"))]
pub use stub::offset;
/// The stub build's sweep path searches, under the names the solidcore build re-exports from its
/// adapter, each unanswered.
#[cfg(not(feature = "solidcore"))]
pub use stub::path::{path_nearest, path_plane_normal};
/// The stub build's exact record queries, as `solidcraft_kernel::query` as in the solidcore build.
#[cfg(not(feature = "solidcore"))]
pub use stub::query;

pub mod affine;
#[cfg(feature = "solidcore")]
pub mod assemble;
#[cfg(feature = "solidcore")]
mod blends;
#[cfg(feature = "solidcore")]
pub use blends::{
    chamfer_vertices, fillet_chord, fillet_g2, fillet_g2_corners, fillet_g2_with_g2_corners, fillet_radii, fillet_tapered, fillet_two_distances,
    fillet_variable, fillet_variable_points, fillet_variable_spline, fillet_variable_spline_chain,
};
#[cfg(feature = "solidcore")]
mod closest;
#[cfg(feature = "solidcore")]
pub use closest::point_closest;
pub mod continuity;
pub mod curves;
pub mod developables;
#[cfg(feature = "solidcore")]
mod exchange;
#[cfg(feature = "solidcore")]
pub use exchange::{decode_native_body, step_brep_with_forms, step_string};
#[cfg(feature = "solidcore")]
pub mod dxf;
pub mod evaluate;
/// Open CASCADE beside solidcore, for measurement: which kernel runs what it takes.
#[cfg(feature = "backend-occt")]
pub mod foreign;
pub mod form_maths;
#[cfg(feature = "solidcore")]
pub mod hatch;
pub mod held_kernel;
#[cfg(feature = "solidcore")]
mod modelling;
#[cfg(feature = "solidcore")]
pub use modelling::{
    boolean, box_solid, chamfer, chamfer_carrying_face, chamfer_end, chamfer_sides, chamfer_sides_carrying_face, cylinder, draft, extrude,
    extrude_planar_regions, extrude_tapered, extrude_tapered_between, extrude_whole_sides, fillet, fillet_each, fillet_removing, fillet_setback,
    loft, loft_regions, loft_to_point, loft_to_point_tangent, loft_to_point_with_rails, loft_with_rails, mirror_symmetric, offset_faces, revolve,
    revolve_joining_arcs, revolve_joining_arcs_and_curves, revolve_whole, revolve_whole_sides, shell, sphere, split_body, split_body_by_faces,
    split_body_by_sheet_where_it_cuts, split_faces, split_faces_where_crossed, split_faces_with_map, sweep, sweep_helix, sweep_helix_radial,
    sweep_point_path_with, sweep_whole_sides, sweep_with, swept_volume, thicken, torus, transform_face, trim_keep, wedge,
};

/// SolidCraft's kernel interface: the trait each kernel's adapter implements, its operations,
/// inputs and errors. The router's own, so the stub build has it too.
pub use solidcraft_kernel_api as api;
/// A sweep path's segment, kernel-api's `PathSpan` under the name the applications use, in every
/// build: the type the solidcore adapter re-exports as `PathSeg` too.
pub use solidcraft_kernel_api::PathSpan as PathSeg;
/// kernel-api's fit words (a blend's size notes) and a sketch segment's record curve, in every
/// build: the same items the solidcore adapter re-exports.
pub use solidcraft_kernel_api::brep_values::sketch_record_curve;
pub use solidcraft_kernel_api::face_sources::{CapSignature, FaceSource};
pub use solidcraft_kernel_api::fit::{
    BlendFit, built_fit_note, largest_fit_note, named_blend_fit, named_fit, names_largest_fit, scale_fit_note, with_fit_note, without_fit_note,
};
pub use solidcraft_kernel_api::validation::Validation;
/// kernel-api's value types the application names at the root, in every build: the same items the
/// solidcore adapter re-exports, so the stub build has them too.
pub use solidcraft_kernel_api::{
    ChamferSide, Construction, Continuity, DraftCorner, EndChamfer, ErrorCode, FilletTurn, RailFit, SweepOrientation, TrimKeep,
};
pub use solidcraft_kernel_api::{EdgeExact, FaceExact};
/// Meshes fitted as solids and repaired, by the kernel that runs the call.
pub mod mesh_fit;
/// A morph's checks, answered by the kernel that runs the call.
pub mod morph;
#[cfg(feature = "solidcore")]
pub mod nets;
#[cfg(feature = "solidcore")]
pub mod ops;
#[cfg(feature = "solidcore")]
pub use ops::transform;
#[cfg(feature = "solidcore")]
pub mod planar;
pub mod points;
pub mod probe;
pub mod profiles;
#[cfg(feature = "solidcore")]
pub mod projection;
#[cfg(feature = "solidcore")]
pub mod query;
pub mod record_eval;
pub use record_eval::{RecordCurve, RecordEvaluator, RecordSurface, record_curve, record_eval, record_surface};
#[cfg(feature = "solidcore")]
mod report;
pub mod result_versions;
pub mod runtime;
#[cfg(feature = "solidcore")]
pub use report::{KernelRoute, active_backend, kernel_route, persistent_cache_backend, route_spelling, route_spelling_words};
#[cfg(feature = "solidcore")]
pub mod sections;
#[cfg(feature = "solidcore")]
mod sheets;
#[cfg(feature = "solidcore")]
pub use sheets::{
    extrude_sheet, extrude_sheet_whole_curves, loft_sheet, loft_sheet_with_rails, revolve_sheet, revolve_sheet_legacy_sides,
    revolve_sheet_whole_curves, sweep_sheet, sweep_sheet_point_path_whole_curves, sweep_sheet_point_path_with, sweep_sheet_points,
    sweep_sheet_points_with, sweep_sheet_whole_curves, sweep_sheet_with,
};
#[cfg(feature = "solidcore")]
pub mod splitface;
/// The stub kernel: the router's answers in a build without solidcore (§3, "The acceptance test").
#[cfg(not(feature = "solidcore"))]
pub mod stub;
#[cfg(feature = "solidcore")]
mod surface_ops;
#[cfg(feature = "solidcore")]
pub use surface_ops::{
    blend_between, copy_faces, extend, morph_surface, patch_edges, patch_edges_on_face, remove_faces, reverse_faces, stitch, unstitch,
};
#[cfg(feature = "solidcore")]
pub mod surfaces;
#[cfg(feature = "solidcore")]
pub mod tessellate;
#[cfg(feature = "solidcore")]
pub mod threads;

pub use continuity::{Builds, built_by, continuity_levels};
pub use runtime::stop_token;
/// Progress and cancellation for long kernel work, kernel-api's in every build: the same watch the
/// solidcore adapter's work checks.
pub use solidcraft_kernel_api::watch;

use solidcraft_kernel_api::OpKind;

/// A kernel compiled into this build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    /// solidcore, through its adapter (`solidcraft_kernel_solidcore::backend::Solidcore`): the
    /// kernel SolidCraft maintains, and the default.
    #[cfg(feature = "solidcore")]
    Solidcore,
    /// No kernel: the stub build (`--no-default-features`, `cargo xtask kernel-stub`), which has
    /// solidcore removed and runs no modelling operation.
    #[cfg(not(feature = "solidcore"))]
    Stub,
}

/// The kernel providing the sampled-path and cage queries for a pipe sweep.
pub fn pipe_geometry() -> Result<&'static dyn solidcraft_kernel_api::pipe::PipeGeometry> {
    match which(solidcraft_kernel_api::OpKind::Sweep) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(&solidcraft_kernel_solidcore::backend::Solidcore),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(KernelError::Failed(stub::NO_KERNEL.into())),
    }
}

/// The kernel that runs `op`. Only solidcore is compiled in, so it runs every operation; the stub
/// build has none. Marks `op`'s family used on this thread ([`result_versions::take_used`]).
#[must_use]
pub fn which(op: OpKind) -> Which {
    result_versions::mark(op);
    #[cfg(feature = "solidcore")]
    return Which::Solidcore;
    #[cfg(not(feature = "solidcore"))]
    return Which::Stub;
}

#[cfg(all(test, feature = "solidcore"))]
mod tests {
    use super::*;

    #[test]
    fn this_build_runs_every_operation_on_solidcore() {
        for &op in OpKind::ALL {
            assert_eq!(which(op), Which::Solidcore, "{}", op.name());
        }
    }
}
