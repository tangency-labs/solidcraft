//! solidcore's side of the kernel entry points, one module per family of the interface
//! ([`modelling`]): each runs the operation on solidcore through its
//! adapter (`crate::backend::Solidcore`), after asking a registered kernel where one is. Which
//! kernel runs an operation is the router's choice (`crates/kernel`'s `which`), never this
//! crate's (`docs/design/kernel-layer.md` §1). The families whose dispatch moved up live in the
//! router: exchange, developables, probe, nets, hatch, sections, runtime, planar, tessellate, threads, dxf,
//! affine, profiles, curves, points, projection, query.

pub(crate) mod held_kernel;

#[cfg(feature = "backend-occt")]
pub mod foreign;
mod modelling;

pub(crate) use modelling::*;
