//! # solidcore-faceted
//!
//! Faceted geometry: the source facets and profile sweeps of interchange files, mended,
//! repaired and triangulated (`faceted_exchange`), open plane cuts of an indexed mesh
//! (`mesh_cut`), two closed meshes joined, cut or intersected (`mesh_combine`), and the reduction of an indexed mesh that
//! keeps it manifold (`mesh_reduce`, which `faceted_exchange` uses). A layer of the kernel: it
//! builds on `solidcore-kernel`, and nothing below it names it.
//!
//! The modules keep their paths: the kernel's modules are re-exported under their own names, so
//! `crate::<module>::…` resolves as it did.
#![forbid(unsafe_code)]

pub mod faceted_exchange;
pub mod feature_simplify;
pub mod mesh_combine;
pub mod mesh_cut;
pub mod mesh_reduce;

pub(crate) use solidcore_kernel::{
    blend, error, eval, geom, math, Result, SolidError, Transform, Vec3,
};
