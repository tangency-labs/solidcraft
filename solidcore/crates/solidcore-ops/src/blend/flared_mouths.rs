//! Which faces' countersinks took more than their mouths out of a concave blend
//! (tangency-labs/solidcraft#40756; the kernel's [`solidcore::blend::flared_mouths`]).

use solidcore::blend::flared_mouths::{self, flared_mouths, runs_on};

use super::{kernel_carried_face, with_body, CarriedFace};
use crate::{Body, Error, Result};

/// Whether a face of `body` may lie on a cone, so that [`flares_run_on`] may find a countersink
/// (the kernel's [`flared_mouths::may_have_cones`]).
///
/// # Errors
/// The kernel's refusals.
pub fn may_have_cones(body: &Body) -> Result<bool> {
    super::measure_body("may_have_cones", body, |_, b| {
        flared_mouths::may_have_cones(b)
    })
}

/// Those of `found`, the flat faces beside a concave edge of `body` ([`super::carried_faces`],
/// indexed by `order`), on which a countersink opens whose cone runs on out of the face in `made`, a
/// blend of that edge: there the cone took more of the blend than its mouth.
///
/// # Errors
/// [`Error::Argument`] for a face past the body's; the kernel's refusals; those of
/// [`Body::copy_with_order`].
pub fn flares_run_on(
    body: &Body,
    order: &crate::Order,
    found: &[CarriedFace],
    made: &Body,
) -> Result<Vec<CarriedFace>> {
    let (copy, mapped) = body.copy_with_order(order)?;
    let mouths = with_body("flares_run_on", &copy, |k, b| {
        let mut mouths = Vec::new();
        for c in found {
            let Some(&face) = mapped.faces.get(c.face) else {
                return Ok(Err(Error::Argument));
            };
            mouths.push((*c, flared_mouths(k, b, &kernel_carried_face(c, face))?));
        }
        Ok(Ok(mouths))
    })??;
    if mouths.iter().all(|(_, m)| m.is_empty()) {
        return Ok(Vec::new());
    }
    super::measure_body("flares_run_on", made, |k, b| {
        let mut out = Vec::new();
        for (c, m) in &mouths {
            if runs_on(k, b, m)? {
                out.push(*c);
            }
        }
        Ok(Ok(out))
    })?
}

/// How far from its edge a chamfer reaches along the further of its two faces that takes `distance`
/// along one and stands at `angle` (in radians) to it. `c`: one of the faces, as
/// [`super::carried_faces`] gives it for a round of radius `distance`. `None` where the chamfer never
/// meets the other face.
#[must_use]
pub fn chamfer_reaches(c: &CarriedFace, distance: f64, angle: f64) -> Option<f64> {
    let [contact, _] = c.contact;
    flared_mouths::chamfer_reaches(contact, distance, distance, angle)
}
