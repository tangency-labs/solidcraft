//! The stub build's STEP and IGES export, under the solidcore build's names: kernel-api's values
//! ([`solidcraft_kernel_api::step_export`]) over the stub's body, every write and translation
//! refused, and no like features found.
// The refusals answer without reading their arguments.
#![allow(unused_variables)]

use solidcraft_kernel_api::step_export::{CurveSet, RoundFeature, StepExport, StepHeader, StepPmi};

use super::NO_KERNEL;
use crate::{Body, KernelError, Result};

/// A named, optionally coloured body to export, over the stub's body.
pub type ExportBody<'a> = solidcraft_kernel_api::step_export::ExportBody<'a, Body>;
/// A part or assembly to export, over the stub's body.
pub type ExportProduct<'a> = solidcraft_kernel_api::step_export::ExportProduct<'a, Body>;

fn refused<T>(what: &str) -> Result<T> {
    Err(KernelError::Failed(format!("{what}: {NO_KERNEL}")))
}

/// Bodies as STEP text.
///
/// # Errors
/// Always, in the stub build.
pub fn step_export_bodies(bodies: &[ExportBody], header: &StepHeader) -> Result<String> {
    refused("STEP export")
}

/// Bodies as STEP text with semantic PMI on their faces and edges.
///
/// # Errors
/// Always, in the stub build.
pub fn step_export_bodies_with_pmi(
    bodies: &[ExportBody],
    header: &StepHeader,
    face_name: impl Fn(usize, usize) -> String,
    pmi: &StepPmi,
) -> Result<StepExport> {
    refused("STEP export")
}

/// Bodies and curves as STEP text with semantic PMI on the bodies' faces and edges.
///
/// # Errors
/// Always, in the stub build.
pub fn step_export_bodies_with_curves(
    bodies: &[ExportBody],
    curves: &[CurveSet],
    header: &StepHeader,
    face_name: impl Fn(usize, usize) -> String,
    pmi: &StepPmi,
) -> Result<StepExport> {
    refused("STEP export")
}

/// Products, their curves and their placements as STEP text.
///
/// # Errors
/// Always, in the stub build.
pub fn step_export_products_with_curves(products: &[ExportProduct], curves: &[Vec<CurveSet>], root: usize, header: &StepHeader) -> Result<String> {
    refused("STEP export")
}

/// Products and their placements as STEP text.
///
/// # Errors
/// Always, in the stub build.
pub fn step_export_products(products: &[ExportProduct], root: usize, header: &StepHeader) -> Result<String> {
    refused("STEP export")
}

/// Products and their placements as STEP text, each product with the semantic PMI on its own bodies.
///
/// # Errors
/// Always, in the stub build.
pub fn step_export_products_with_pmi(
    products: &[ExportProduct],
    curves: &[Vec<CurveSet>],
    root: usize,
    header: &StepHeader,
    pmi: &[StepPmi],
) -> Result<String> {
    refused("STEP export")
}

/// Bodies as IGES text.
///
/// # Errors
/// Always, in the stub build.
pub fn iges_export_bodies(bodies: &[ExportBody], header: &StepHeader) -> Result<String> {
    refused("IGES export")
}

/// Bodies and the curves of sketches as IGES text.
///
/// # Errors
/// Always, in the stub build.
pub fn iges_export_bodies_with_curves(bodies: &[ExportBody], curves: &[CurveSet], header: &StepHeader) -> Result<String> {
    refused("IGES export")
}

/// IGES cards restated as STEP.
///
/// # Errors
/// Always, in the stub build.
pub fn iges_to_step_bytes(bytes: &[u8], decode: &dyn Fn(&[u8]) -> String) -> std::result::Result<(String, Vec<String>), String> {
    Err(format!("IGES import: {NO_KERNEL}"))
}

/// The whole round holes and bosses of `b`, grouped into like features.
///
/// # Errors
/// Always, in the stub build.
pub fn like_features(b: &Body) -> Result<Vec<Vec<RoundFeature>>> {
    refused("like features")
}

/// STEP text for the given bodies as one part, written as `system`.
///
/// # Errors
/// Always, in the stub build: it writes no STEP.
pub fn step_export(bodies: &[&Body], system: &str) -> Result<String> {
    refused("STEP export")
}

/// A STEP export of `bodies` whose faces carry their ids, written as `system`.
///
/// # Errors
/// Always, in the stub build: it writes no STEP.
pub fn step_export_with_face_ids(bodies: &[&Body], system: &str) -> Result<StepExport> {
    let _ = (bodies, system);
    Err(KernelError::Failed(format!("STEP export: {NO_KERNEL}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stub_exports_nothing() {
        let header = StepHeader::default();
        assert!(step_export_bodies(&[], &header).is_err_and(|e| e.to_string().contains(NO_KERNEL)));
        assert!(step_export_products(&[], 0, &header).is_err());
        assert!(step_export_products_with_pmi(&[], &[], 0, &header, &[]).is_err());
        assert!(step_export_bodies_with_pmi(&[], &header, |_, _| String::new(), &StepPmi::default()).is_err());
        assert!(iges_export_bodies(&[], &header).is_err());
        assert!(iges_to_step_bytes(b"", &|_| String::new()).is_err_and(|e| e.contains(NO_KERNEL)));
    }
}
