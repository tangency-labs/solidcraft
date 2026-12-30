//! The router's bodies built face by face ([`solidcraft_kernel_api::assembly`]), as
//! `solidcraft_kernel::assemble`: a feature that rebuilds part of a body from its own topology (an
//! emboss on a cylinder, a raised band) takes the body's record apart into an [`Assembly`], edits
//! it, and hands it to the kernel, which finishes it into a record and makes the body.
//!
//! Solidcore always finishes the assembly and makes the body; the route's kernel is not asked to
//! make it, as it is for the modelling operations. An assembly is record bookkeeping, not a shape
//! a kernel models. Its vertices and edges are numbered as `from`'s record, its edge uses carry
//! record pcurves and its history is over `from`'s record faces, so a kernel making it would have
//! to understand the record's order, which the exact exchange (`solidcraft_kernel_api::exact`)
//! spares every adapter. Finishing it (pcurves, seams, canonical order) is solidcore's assembly
//! stage, the one that assembles every body read from a file, and a second copy of it in each
//! kernel would be a second implementation of one job.
//!
//! So assembling is the general "build a body from these faces" operation with one
//! implementation: when the route names a kernel for it, that kernel takes solidcore's finished
//! body through its import ([`solidcraft_kernel_api::HeldKernel::import`]) at once, counted as an
//! import for `assemble`, and holds it for the operations that follow. A kernel that does not
//! import it is a fallback, refused when the run refuses solidcore's answers. The body itself, its
//! record and its history are solidcore's either way. The features that build assemblies (emboss,
//! raised band, lip) stay feature code in `feature-plastic`; a kernel that raises a lip's band
//! itself is asked for it first ([`held_raise_band`]), so a body it holds is not taken apart.

use solidcraft_kernel_api::{Modelling, OpKind};

/// The assembly and its plain edits: kernel-api's, which every build has.
pub use solidcraft_kernel_api::assembly::{AEdge, AFace, AUse, Assembly, AssemblyError, Finished};
use solidcraft_kernel_api::record::brep::history::FaceProv;

use crate::{Body, Result, Which, which};
use solidcraft_kernel_api::record::Vec3;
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
        Which::Solidcore => {
            crate::held_kernel::only_solidcore(&[from], OpKind::Assemble.name())?;
            taken(Solidcore.assemble(assembly, Some((from, faces))))
        }
    }
}

/// The body `assembly` builds, with no history.
///
/// # Errors
/// As [`body_with_history`].
pub fn body(assembly: &Assembly) -> Result<Body> {
    match which(OpKind::Assemble) {
        Which::Solidcore => {
            crate::held_kernel::only_solidcore(&[], OpKind::Assemble.name())?;
            taken(Solidcore.assemble(assembly, None))
        }
    }
}

/// The band of the planar face of `body` at `at` raised by `height` along the face's normal,
/// `width` wide along its outer loop (`outside`) or its inner loop (a plastic part's lip), as the
/// kernel holding `body` raises it ([`solidcraft_kernel_api::HeldKernel::raise_band`]) when the
/// route asks that kernel first for assembling: its body, adopted with its history over `[body]`,
/// or its refusal. `None` when the body is solidcore's or another kernel's, or the kernel does not
/// raise bands, fails or panics (counted, logged; never refused for the run's fallback policy):
/// the lip is built from solidcore's form of the body then (`feature-plastic`'s
/// `lip::raise_band`), as every assembly is.
pub fn held_raise_band(body: &Body, at: Vec3, width: f64, height: f64, outside: bool) -> Option<Result<Body>> {
    let held = body.held_body()?;
    let what = OpKind::Assemble.name();
    if solidcraft_kernel_api::asked::active_for(what)?.backend() != held.backend() {
        return None;
    }
    let made = crate::held_kernel::offer(what, |k| k.raise_band(held, at, width, height, outside))?;
    Some(made.and_then(|made| solidcraft_kernel_solidcore::adopt::made_from(made, body)))
}

/// Solidcore's assembled body `made`, taken by the kernel the route asks first for assembling
/// through its import, which is kept with the body's record for the operations that follow
/// ([`crate::held_kernel::holds`]). The body is returned as solidcore made it.
///
/// # Errors
/// Solidcore's refusal; or, when the run refuses solidcore's answers, that the route's kernel did
/// not import the body.
fn taken(made: Result<Body>) -> Result<Body> {
    let body = made?;
    match crate::held_kernel::holds(&body, OpKind::Assemble.name()) {
        Some(Err(refused)) => Err(refused),
        Some(Ok(_)) | None => Ok(body),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel_api::record::Vec3;

    fn cube() -> Assembly {
        let cube = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 3.0)).expect("a box");
        Assembly::from_record(cube.record()).expect("a box's record taken apart")
    }

    /// With no kernel registered, the body is solidcore's own, record for record.
    #[test]
    fn an_assembled_body_is_solidcores() {
        let assembly = cube();
        let want = Solidcore.assemble(&assembly, None).expect("solidcore assembles a box");
        let got = body(&assembly).expect("the router assembles a box");
        assert!(got.held_body().is_none());
        assert_eq!(got.record(), want.record());
    }

    /// With the loopback registered, it imports the assembled body at once and keeps the import
    /// for the next operation; the body and its record stay solidcore's.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_loopback_takes_the_assembled_body() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        let assembly = cube();
        let want = Solidcore.assemble(&assembly, None).expect("solidcore assembles a box");
        let got = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), || body(&assembly)).expect("assembled");
        assert_eq!(got.record(), want.record(), "solidcore's record");
        assert!(solidcraft_kernel_solidcore::adopt::kept_import(&got, NAME).is_some(), "the loopback imported it");
        assert!(solidcraft_kernel_solidcore::adopt::kept_import(&want, NAME).is_none(), "solidcore's own run is not imported");
    }
}
