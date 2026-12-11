//! The plain data of a solidcore failure, shared by the kernel, its operations and the
//! applications built on them: the stable kind of a failure ([`ErrorKind`]), how a caller
//! responds to it ([`Response`]), the size that builds where a refusal computed one ([`Fit`]),
//! what to do about it ([`Remedy`], a function of the kind and the fit), and what failed as
//! stable data ([`FailureCode`], with the error's class, [`ErrorClass`]).
//!
//! Every kind's code is in the kinds registry, `kinds.txt` beside this crate's manifest: one row
//! per code, never reused, never renumbered and never changed in meaning. The kind test checks
//! the enum against it both ways.
//!
//! The crate depends on no workspace crate (`docs/layers.md`): the kernel re-exports its types
//! under `solidcore::error`, and a crate above the kernel can name them without the kernel.
#![forbid(unsafe_code)]

mod code;
mod fit;
mod kind;
mod remedy;
mod response;

pub use code::{ErrorClass, FailureCode};
pub use fit::{Bound, Fit, FitKind, FitMeasure};
pub use kind::ErrorKind;
pub use remedy::{InputChange, Remedy};
pub use response::Response;
