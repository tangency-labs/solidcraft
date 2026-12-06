//! The kernel router: SolidCraft's one door to a B-rep kernel (docs/design/kernel-layer.md §1).
//!
//! Every app crate calls the kernel through this crate's paths (`solidcraft_kernel::fillet`,
//! `solidcraft_kernel::Body`, ...). It names no kernel itself: solidcore's adapter, the kernel we
//! ship, is `crates/kernel-solidcore`, and the other kernels compiled in reach the app through the
//! kernel interface (`crates/kernel-api`) and the router's registration (`held_kernel`).
//!
//! Every other item is the adapter's, re-exported under the same path it always had (§12, step 10:
//! the split moved the code and changed no caller). The router's own parts live here, and an item
//! defined here shadows the adapter's of the same name: [`held_kernel`], the registration of the
//! kernels compiled in. The router's dispatch moves up into this crate function by function.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub use solidcraft_kernel_solidcore::*;

pub mod held_kernel;
