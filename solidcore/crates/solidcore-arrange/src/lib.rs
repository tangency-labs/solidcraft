//! # solidcore-arrange
//!
//! 2D layout: outlines packed on sheets ([`arrange`]), the footprints of bodies seen from above,
//! the flat sides a body can be laid on and the turns that lay it there. A layer of the kernel: it
//! builds on `solidcore-kernel` and `solidcore-hlr`, and nothing below it names it; the
//! `solidcore` facade re-exports [`arrange`].
//!
//! Not upstream: SolidCraft's Arrange (tangency-labs/solidcraft#21454), whose layout maths lives
//! in the kernel so the application computes no geometry (docs/layers.md §3).
//!
//! The module keeps its path: the kernel's modules are re-exported under their own names, so
//! `crate::<module>::…` resolves as it did.
#![forbid(unsafe_code)]

pub mod arrange;

pub(crate) use solidcore_hlr::hlr;
pub(crate) use solidcore_kernel::{eval, math, prism};
