//! # solidcore-hlr
//!
//! Exact orthographic hidden lines for placed B-rep bodies: edges and face silhouettes projected
//! from their exact curves and classified visible, hidden or uncertain. A layer of the kernel: it
//! builds on `solidcore-kernel`, and nothing below it names it.
//!
//! The module keeps its path: the kernel's modules are re-exported under their own names, so
//! `crate::<module>::…` resolves as it did.
#![forbid(unsafe_code)]

pub mod hlr;

pub(crate) use solidcore_kernel::{blend, eval, math, nurbs, prism};
