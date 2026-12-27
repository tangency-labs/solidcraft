//! # solidcore-develop
//!
//! Development: a developable surface laid flat by a map that keeps lengths and angles, and the
//! flat folded back onto the surface. A layer of the kernel: it builds on `solidcore-kernel`, and
//! nothing below it names it.
//!
//! The module keeps its path: the kernel's modules are re-exported under their own names, so
//! `crate::<module>::…` resolves as it did.
#![forbid(unsafe_code)]

pub mod develop;

pub(crate) use solidcore_kernel::{
    blend, error, eval, geom, kernel, math, nurbs, prism, Result, SolidError,
};
