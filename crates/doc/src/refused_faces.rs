//! A kernel refusal that names a face of the body a feature works on, as the faces the feature
//! refused ([`DocError::RefusedFaces`]): its dialog lists them and lights each in the view. The
//! face is the kernel's to name ([`kernel::api::CallError::face`], in the body's record order);
//! this only says it as the design does: its name, the feature that made it, and its kind by
//! its surface. Nothing is measured here.

use solidcraft_kernel::{self as kernel, FaceSurface, KernelError, OffsetCause};

use crate::{DocError, Document, ModelBody, RefusedFace, RefusedFaces, RefusedGroup, RefusedKind, RefusedWhy};

/// `e`, the kernel's error for an operation on `mb` (the body before the feature), as the faces
/// it refused where it names one of `mb`'s faces, and as it is otherwise. The words and the
/// kernel call's failure code stay the error's own.
pub(crate) fn of_kernel(doc: &Document, mb: &ModelBody, e: KernelError) -> DocError {
    let (face, cause) = match &e {
        KernelError::Wrapper { error, .. } => (error.face, error.offset),
        _ => (None, None),
    };
    let Some(face) = face.filter(|&f| f < mb.body.face_count()) else { return DocError::Kernel(e) };
    let names = crate::naming::face_names(mb);
    let name = names.get(face).cloned().unwrap_or_else(|| format!("face {face}"));
    let feature = made_by(doc, &name);
    let kind = match kernel::face_surface(&mb.body, face) {
        Some(FaceSurface::Plane { .. }) => RefusedKind::Flat,
        Some(FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. }) => RefusedKind::Curved,
        Some(FaceSurface::Sphere { .. } | FaceSurface::Torus { .. }) => RefusedKind::Rounded,
        None => RefusedKind::Freeform,
    };
    let why = match cause {
        Some(OffsetCause::FaceCloses) => RefusedWhy::Closes,
        Some(OffsetCause::EdgeVanishes) => RefusedWhy::EdgeVanishes,
        Some(OffsetCause::LoopsCross) => RefusedWhy::LoopsCross,
        Some(OffsetCause::LoopGap) => RefusedWhy::LoopGap,
        Some(OffsetCause::FailsCheck) => RefusedWhy::FailsCheck,
        Some(OffsetCause::NotManifold) => RefusedWhy::NotManifold,
        _ => RefusedWhy::Other,
    };
    let code = kernel::failure::code_for(&e);
    let message = e.to_string();
    let faces = RefusedFaces {
        body: mb.name.clone(),
        head: message.clone(),
        groups: vec![RefusedGroup { why, faces: vec![RefusedFace { face, name, feature, kind }] }],
    };
    DocError::RefusedFaces { message, faces: Box::new(faces), code }
}

/// The name of the feature a face named `name` (`F15:side`) was made by, where the design has it.
fn made_by(doc: &Document, name: &str) -> Option<String> {
    let id: u64 = name.strip_prefix('F')?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
    doc.features.iter().find(|f| f.id == id).map(|f| f.name.clone())
}
