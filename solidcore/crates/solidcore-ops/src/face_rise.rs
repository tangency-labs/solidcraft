//! How far a curved face rises above a plane inside a cylinder, and where a ray re-enters a
//! body's material, on a body and its record. The kernel computes both
//! (`solidcore::query::face_rise`); this module reads the record and converts.

use solidcore_record::brep::Brep;

use crate::body::Body;
use crate::error::{Error, Result};
use crate::order::{self, Order};
use crate::session::with_body;

/// How far record face `face` of `body` rises along `axis` above the plane through `foot`,
/// inside the cylinder of `radius` about `axis` through `foot`. `face_normal` is the face's
/// outward unit normal at `foot`; a face whose surface is a spline net is bounded by adaptive
/// subdivision of its net, any other face (and a net whose bound does not settle) by rays.
/// `None` where the face is not reached.
///
/// # Errors
/// [`Error::Argument`] for a face index past the record's faces; kernel query errors.
pub fn face_rise_in_cylinder(
    body: &Body,
    order: &Order,
    record: &Brep,
    face: usize,
    foot: [f64; 3],
    face_normal: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    tolerance: f64,
) -> Result<Option<f64>> {
    let f = order::face(order, face)?;
    let rec = record.faces.get(face).ok_or(Error::Argument)?;
    let net = match solidcore_convert::surface(&rec.surface) {
        Ok(surface) => with_body("face_rise_in_cylinder", body, |k, b| {
            Ok(solidcore::query::face_rise::spline_face_rise(
                k,
                b,
                f,
                &surface,
                rec.domain,
                foot,
                face_normal,
                axis,
                radius,
                tolerance,
            ))
        })
        .ok()
        .flatten(),
        Err(_) => None,
    };
    if net.is_some() {
        return Ok(net);
    }
    let ray = with_body("face_rise_in_cylinder", body, |k, b| {
        Ok(solidcore::query::face_rise::ray_face_rise(
            k, b, f, foot, axis, radius,
        ))
    })?;
    Ok((ray > 0.0).then_some(ray))
}

/// Whether `body` re-enters material along `direction` from `origin` after an air gap, within
/// `reach` of the line through `origin` (heights in `[0, top]`; `slack` is the separation a
/// sample must clear), returning the lowest re-entry height found.
///
/// # Errors
/// Kernel query errors from ray intersection or point classification.
pub fn material_reentry_along(
    body: &Body,
    origin: [f64; 3],
    direction: [f64; 3],
    reach: f64,
    top: f64,
    slack: f64,
) -> Result<Option<f64>> {
    with_body("material_reentry_along", body, |k, b| {
        solidcore::query::face_rise::material_reentry_along(
            k, b, origin, direction, reach, top, slack,
        )
    })
}
