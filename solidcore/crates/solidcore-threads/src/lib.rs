//! # solidcore-threads
//!
//! Screw threads: the catalogue of the standards' threads, their limits and profiles worked out
//! from each standard's rules, custom threads and tap drills. A layer of the kernel: it builds on
//! `solidcore-kernel`, and nothing below it names it.
//!
//! The module keeps its path: the kernel's modules are re-exported under their own names, so
//! `crate::<module>::…` resolves as it did.
#![forbid(unsafe_code)]

pub mod threads;

pub(crate) use solidcore_kernel::{error, math, Result, SolidError};
