//! The router's bodies built face by face ([`solidcraft_kernel_api::assembly`]), as
//! `solidcraft_kernel::assemble`: a feature that rebuilds part of a body from its own topology (an
//! emboss on a cylinder, a raised band) takes the body's record apart into an [`Assembly`], edits
//! it, and hands it to the kernel, which finishes it into a record and makes the body.
//!
//! Unlike the modelling operations, this one is not asked of the route's kernel first: solidcore
//! always makes the body. An assembly is record bookkeeping, not a shape a kernel models. Its
//! vertices and edges are numbered as `from`'s record, its edge uses carry record pcurves and its
//! history is over `from`'s record faces, so a kernel taking it would have to understand the
//! record's order, which the exact exchange (`solidcraft_kernel_api::exact`) spares every adapter.
//! Finishing it (pcurves, seams, canonical order) is solidcore's assembly stage, the one that
//! assembles every body read from a file, and a second copy of it in each kernel would be a
//! second implementation of one job. So the body is solidcore's; a route that names another
//! kernel meets it at the next operation, which imports it (counted as imported), and a route
//! that refuses solidcore's answers never sees it as a fallback.
//!
//! The direction (`docs/design/kernel-layer.md` §12): assembling stays the one finishing stage in
//! solidcore and becomes the general "build a body from these faces" operation, with the finished
//! body handed to the route's kernel through its import. The features that build assemblies
//! (emboss, raised band, lip) stay feature code in `feature-plastic`.

use solidcraft_kernel_api::{Modelling, OpKind};

/// The assembly and its plain edits: kernel-api's, which every build has.
pub use solidcraft_kernel_api::assembly::{AEdge, AFace, AUse, Assembly, AssemblyError, Finished};
use solidcraft_kernel_api::record::brep::history::FaceProv;

use crate::{Body, Result, Which, which};
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The body `assembly` builds, with the history over the one operand `from` whose faces are
/// `faces` (in the assembly's face order, taken-away faces skipped): each kept edge the operand
/// edge it is, each re-made one the operand edges it is a piece of, each new one where its two
/// faces meet. Its faces and edges are numbered as its record's.
///
/// # Errors
/// The kernel's refusal: an assembly it cannot finish (a face whose boundary is not on its
/// surface, an edge use with no pcurve), or a history with fewer faces than the body.
pub fn body_with_history(assembly: &Assembly, from: &Body, faces: Vec<FaceProv>) -> Result<Body> {
    match which(OpKind::Assemble) {
        Which::Solidcore => Solidcore.assemble(assembly, Some((from, faces))),
    }
}

/// The body `assembly` builds, with no history.
///
/// # Errors
/// As [`body_with_history`].
pub fn body(assembly: &Assembly) -> Result<Body> {
    match which(OpKind::Assemble) {
        Which::Solidcore => Solidcore.assemble(assembly, None),
    }
}
