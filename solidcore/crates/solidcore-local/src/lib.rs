//! # solidcore-local
//!
//! Local constructions on a body's faces and edges: the wedge a deleted round or chamfer leaves
//! between two walls, the plane that cuts a chamfered vertex's corner off, where points fall
//! along a profile edge, where a straight edge's trim ends, and how many layers of material a line
//! runs in. A layer of the kernel: it builds on `solidcore-kernel`, and nothing below
//! it names it.
//!
//! The modules keep their paths: the kernel's modules are re-exported under their own names, so
//! `crate::<module>::…` resolves as it did.
#![forbid(unsafe_code)]

pub mod cone_plug;
pub mod flat_cap;
pub mod gap_wedge;
pub mod line_layers;
pub mod line_split;
pub mod line_trims;
pub mod open_direction;
pub mod vertex_chamfer;

pub(crate) use solidcore_kernel::{eval, math};
