//! The kernel router: SolidCraft's one door to a B-rep kernel (docs/design/kernel-layer.md §1).
//!
//! Every app crate calls the kernel through this crate's paths (`solidcraft_kernel::fillet`,
//! `solidcraft_kernel::Body`, ...). It names no kernel itself: solidcore's adapter, the kernel we
//! ship, is `crates/kernel-solidcore`, and the other kernels compiled in reach the app through the
//! kernel interface (`crates/kernel-api`) and the router's registration (`held_kernel`).
//!
//! The router's own parts live here: [`held_kernel`], the registration of the kernels compiled
//! in; [`which`], the kernel that runs each operation; and the families whose dispatch moved up
//! ([`affine`], [`assemble`], [`curves`], [`developables`], [`dxf`], [`hatch`], [`nets`],
//! [`planar`], [`points`], [`probe`], [`profiles`], [`projection`], [`runtime`], [`sections`],
//! [`tessellate`], [`threads`]),
//! each calling a kernel's adapter through the kernel interface. Every other item is still the
//! adapter's, re-exported under the path it always had (§12, step 10: the split moved the code and
//! changed no caller); an item defined here shadows the adapter's of the same name. The rest of
//! the dispatch moves up family by family.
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
pub mod curves;
pub mod developables;
#[cfg(feature = "solidcore")]
pub mod dxf;
pub mod evaluate;
#[cfg(feature = "solidcore")]
pub mod hatch;
pub mod held_kernel;

/// SolidCraft's kernel interface: the trait each kernel's adapter implements, its operations,
/// inputs and errors. The router's own, so the stub build has it too.
pub use solidcraft_kernel_api as api;
/// A sweep path's segment, kernel-api's `PathSpan` under the name the applications use, in every
/// build: the type the solidcore adapter re-exports as `PathSeg` too.
pub use solidcraft_kernel_api::PathSpan as PathSeg;
/// kernel-api's fit words (a blend's size notes) and a sketch segment's record curve, in every
/// build: the same items the solidcore adapter re-exports.
pub use solidcraft_kernel_api::brep_values::sketch_record_curve;
pub use solidcraft_kernel_api::fit::{
    BlendFit, built_fit_note, largest_fit_note, named_blend_fit, named_fit, names_largest_fit, scale_fit_note, with_fit_note, without_fit_note,
};
pub use solidcraft_kernel_api::{EdgeExact, FaceExact};
#[cfg(feature = "solidcore")]
pub mod nets;
#[cfg(feature = "solidcore")]
pub mod planar;
pub mod points;
pub mod probe;
pub mod profiles;
#[cfg(feature = "solidcore")]
pub mod projection;
pub mod runtime;
#[cfg(feature = "solidcore")]
pub mod sections;
/// The stub kernel: the router's answers in a build without solidcore (§3, "The acceptance test").
#[cfg(not(feature = "solidcore"))]
pub mod stub;
#[cfg(feature = "solidcore")]
pub mod tessellate;
#[cfg(feature = "solidcore")]
pub mod threads;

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

/// The kernel that runs `op`. Only solidcore is compiled in, so it runs every operation; the stub
/// build has none.
#[must_use]
pub const fn which(_op: OpKind) -> Which {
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
