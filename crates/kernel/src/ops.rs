//! The router's plain body edits whose dispatch moved up, as `solidcraft_kernel::ops`: joining
//! pieces ([`join_pieces`]). The rest of the module is solidcore's adapter's, re-exported under
//! the path it always had. solidcore's version stays the one implementation, and the stub build
//! keeps its stand-ins (`stub::body::ops`).

pub use solidcraft_kernel_solidcore::ops::*;

use crate::{Body, Result};

/// Bodies apart from each other as one body of several pieces, their face sources carried: none
/// for no pieces, the one piece as it is.
///
/// # Errors
/// The kernel's refusal (records it cannot put side by side).
pub fn join_pieces(pieces: Vec<Body>) -> Result<Option<Body>> {
    solidcraft_kernel_solidcore::ops::join_pieces(pieces)
}
