//! # solidcore-sweep
//!
//! Sweeps, lofts, skins, screw sweeps and prisms (docs/procedural-sweep.md). A layer of the
//! kernel: it builds on `solidcore-kernel`, and nothing below it names it.
//!
//! The modules keep their paths: the kernel's modules are re-exported under their own names,
//! so `crate::<module>::…` resolves as it did, and `sweep` and `prism` join the kernel's parts
//! of them with this crate's.
#![forbid(unsafe_code)]

#[cfg(test)]
mod kernel_tests;
pub mod prism;
pub mod sweep;

pub(crate) use solidcore_kernel::{
    blend, curve, error, eval, geom, kernel, math, nurbs, primitive, profile, query, surface,
    topology, Brep, FaceId, Kernel, Result, SolidError,
};
#[cfg(test)]
pub(crate) use solidcore_kernel::{boolean, mass, CancelToken};
