//! What didn't build, sorted by whose doing it is, so that the message says it rightly:
//!
//! - scx knows that it doesn't do this: [`BackendError::Unsupported`], and nothing else is called that.
//! - scx does it, but not with these values: [`BackendError::Invalid`], or a kind that names the size
//!   that fits, with the reason.
//! - scx should have built it: a [`fault`], and called one, so that it gets reported.
//! - scx can or may do it, and SolidCraft doesn't ask it to yet: [`not_asked`].

use std::collections::BTreeSet;
use std::fmt::Display;

use scx_brep::{EdgeId, FaceId};
use scx_num::error::ErrorKind;
use solidcraft_kernel_api::{BackendError, Place, PlaceOn, Vec3};

use crate::body::ScxBody;

/// scx's error `e` of the kind `kind` at `what`. Every error of scx has a kind; an operation that can
/// name a size that fits ([`BackendError::TooLarge`], [`BackendError::NoRoom`]) does so first and
/// gives the rest to this.
pub(crate) fn sorted(what: &str, kind: ErrorKind, e: impl Display) -> BackendError {
    match kind {
        ErrorKind::Refused => BackendError::Invalid(format!("scx {what}: {e}")),
        ErrorKind::Unsupported => BackendError::Unsupported(format!("scx {what}: {e}")),
        ErrorKind::Exhausted => BackendError::Failed(format!("scx {what}: stopped at the most work one step may take: {e}")),
        ErrorKind::Cancelled => BackendError::Cancelled(what.to_owned()),
        ErrorKind::Defect => fault(what, e),
    }
}

/// A fault in scx or in this adapter at `what`: neither the design nor its values are to blame.
pub(crate) fn fault(what: &str, e: impl Display) -> BackendError {
    BackendError::Failed(format!("scx {what}: this is a fault in the kernel, please report it: {e}"))
}

/// Something SolidCraft doesn't ask of scx yet, `why` saying what.
pub(crate) fn not_asked(what: &str, why: impl Display) -> BackendError {
    BackendError::Failed(format!("scx {what}: SolidCraft doesn't do this with scx yet: {why}"))
}

/// Refuses `edge` of the call's operand `operand` where more than two faces meet along it, for an
/// operation that works between an edge's two faces: which two are meant, nothing says.
///
/// # Errors
/// More than two faces meet there; the error names the place.
#[cfg_attr(not(test), expect(dead_code, reason = "for the operations that work along an edge"))]
pub(crate) fn two_faces_at_most(what: &str, operand: usize, body: &ScxBody, edge: EdgeId) -> Result<(), BackendError> {
    let faces: BTreeSet<FaceId> = body.brep().edge(edge).into_iter().flat_map(|e| e.fins()).map(|fin| fin.face).collect();
    if faces.len() <= 2 {
        return Ok(());
    }
    let point = scx_bodyq::edge_middle(body.brep(), edge).map(|p| Vec3::new(p.x, p.y, p.z));
    let at = point.map_or_else(String::new, |p| format!(" at ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z));
    let error = BackendError::Invalid(format!(
        "scx {what}: {} faces meet along the edge{at}, and this works only on an edge between two. Move the parts that touch there apart, or make them overlap",
        faces.len()
    ));
    let place = Place { on: PlaceOn::Operand(operand), point, edge: Some(body.ids().edge(edge)?), face: None };
    Err(BackendError::Located { error: Box::new(error), at: vec![place] })
}
