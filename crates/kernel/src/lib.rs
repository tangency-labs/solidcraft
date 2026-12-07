//! The kernel router: SolidCraft's one door to a B-rep kernel (docs/design/kernel-layer.md §1).
//!
//! Every app crate calls the kernel through this crate's paths (`solidcraft_kernel::fillet`,
//! `solidcraft_kernel::Body`, ...). It names no kernel itself: solidcore's adapter, the kernel we
//! ship, is `crates/kernel-solidcore`, and the other kernels compiled in reach the app through the
//! kernel interface (`crates/kernel-api`) and the router's registration (`held_kernel`).
//!
//! The router's own parts live here: [`held_kernel`], the registration of the kernels compiled
//! in; [`which`], the kernel that runs each operation; and the families whose dispatch moved up
//! ([`affine`], [`curves`], [`developables`], [`dxf`], [`hatch`], [`nets`], [`planar`], [`points`],
//! [`probe`], [`profiles`], [`projection`], [`runtime`], [`sections`], [`tessellate`], [`threads`]),
//! each calling a kernel's adapter through the kernel interface. Every other item is still the
//! adapter's, re-exported under the path it always had (§12, step 10: the split moved the code and
//! changed no caller); an item defined here shadows the adapter's of the same name. The rest of the dispatch moves up family by family.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub use solidcraft_kernel_solidcore::*;

pub mod affine;
pub mod curves;
pub mod developables;
pub mod dxf;
pub mod hatch;
pub mod held_kernel;
pub mod nets;
pub mod planar;
pub mod points;
pub mod probe;
pub mod profiles;
pub mod projection;
pub mod runtime;
pub mod sections;
pub mod tessellate;
pub mod threads;

pub use runtime::stop_token;

use solidcraft_kernel_api::OpKind;

/// A kernel compiled into this build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    /// solidcore, through its adapter (`solidcraft_kernel_solidcore::backend::Solidcore`): the
    /// kernel SolidCraft maintains, and the default.
    Solidcore,
}

/// The kernel that runs `op`. Only solidcore is compiled in, so it runs every operation.
#[must_use]
pub const fn which(_op: OpKind) -> Which {
    Which::Solidcore
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_build_runs_every_operation_on_solidcore() {
        for &op in OpKind::ALL {
            assert_eq!(which(op), Which::Solidcore, "{}", op.name());
        }
    }
}
