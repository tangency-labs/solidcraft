//! # solidcore-blend
//!
//! Fillets, chamfers, rounds, their corners and setbacks, and fillet removal
//! (docs/generic-blend.md). A layer of the kernel: it builds on `solidcore-kernel` and
//! nothing below it names it.
//!
//! The modules keep their paths: the kernel's modules are re-exported under their own names,
//! so `crate::<module>::…` resolves as it did, and `blend` joins the kernel's parts of it with
//! this crate's.
#![forbid(unsafe_code)]

pub mod blend;
#[cfg(test)]
mod kernel_tests;

pub(crate) use solidcore_kernel::{
    boolean, curve, error, eval, geom, heal, intersect, kernel, mass, math, nurbs, offset,
    primitive, probe38168, profile, query, surface, topology,
};
pub(crate) use solidcore_kernel::{Brep, EntityRef, Kernel, Point3, Result, SolidError, Vec3};
pub(crate) use solidcore_sweep::{prism, sweep};
