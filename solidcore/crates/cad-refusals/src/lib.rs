//! Typed refusals a kernel gives its applications, with their words: why a datum construction
//! ([`DatumRefusal`]) or a dome ([`DomeRefusal`], with the [`DomeShape`] asked for) is refused.
//! They belong to no kernel: solidcore re-exports them under its own paths (`solidcore-ops`' `datum`, the kernel's `error::dome`), and
//! an application's kernel interface names them without naming solidcore, so a build without a
//! kernel has the same types and the same words (`docs/design/kernel-layer.md` §3). The crate
//! computes nothing; mapping a kernel's own failures onto them is the kernel's.
#![forbid(unsafe_code)]

mod datum;
mod dome;
#[cfg(test)]
mod tests;

pub use datum::DatumRefusal;
pub use dome::{DomeRefusal, DomeShape};
