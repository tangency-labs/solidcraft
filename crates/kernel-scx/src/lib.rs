//! scx (<https://github.com/tangency-labs/scx>, Apache-2.0) behind the kernel interface: the
//! adapter that will hold scx's bodies and hand scx's operations to the router.
//!
//! It answers no operation yet: [`ScxKernel`] gives its name and nothing else, so the router runs
//! solidcore for everything asked of it and counts each as declined, or refuses where the
//! fallback is `refuse`. The operations come one family at a time
//! (<https://github.com/tangency-labs/solidcraft/issues/42580>). Only a build with
//! `solidcraft-cli`'s `kernel-scx` feature, off by default, holds it; there `--kernel scx` or
//! `SOLIDCRAFT_KERNEL=scx` chooses it.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use solidcraft_kernel_api::{BackendId, HeldKernel};

/// The kernel's name: what `SOLIDCRAFT_KERNEL`, `--kernel` and `--kernel-route` call it.
pub const NAME: &str = "scx";

/// The scx kernel. It takes no operation yet.
#[derive(Debug, Default)]
pub struct ScxKernel;

impl HeldKernel for ScxKernel {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }
}
