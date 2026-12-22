//! # solidcore-deform
//!
//! Space deformations of bodies and faces (surface morphing). A layer of the kernel: it builds
//! on `solidcore-kernel`, and nothing below it names it.
//!
//! The module keeps its path: the kernel's modules are re-exported under their own names, so
//! `crate::<module>::…` resolves as it did.
#![forbid(unsafe_code)]

pub mod deform;

#[cfg(test)]
pub(crate) use solidcore_kernel::primitive;
pub(crate) use solidcore_kernel::{
    blend, curve, error, geom, intersect, kernel, mass, math, nurbs, query, surface, topology,
};
