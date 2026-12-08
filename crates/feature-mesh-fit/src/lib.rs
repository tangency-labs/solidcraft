//! SolidCraft mesh fitting and scan alignment: bodies rebuilt from meshes.
//!
//! [`untessellator`] is Convert Mesh's Reconstruct method: a mirror of untessellator-rs's
//! `untessellator-core`, copied unchanged (its README says how to sync it).

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

#[cfg(feature = "mesh-convert")]
pub mod mesh_reconstruction;
pub mod ops;
pub mod scan_frame;
pub mod untessellator;
