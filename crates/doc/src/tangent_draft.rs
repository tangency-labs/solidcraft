//! A tangent Draft extends the picked rounds to the limiting plane. Read the
//! whole section before rebuilding it, so no boss, cut or hidden wall is lost.
//! A pattern calls the same operation on the placed picks and placed plane.
use cad_geom::prelude::*;
use cad_geom::tangent_draft as section;
use cad_values::{Plane, Vec2, Vec3};
use solidcraft_kernel::{self as kernel, FaceSurface};

use crate::lineage::Traced;
use crate::{DocError, ModelBody, Result};

fn invalid(message: &str) -> DocError {
    DocError::Invalid(message.into())
}

pub(crate) fn draft(mb: &ModelBody, picks: &[Vec3], neutral: &Plane, pull: Vec3, angle: f64, tangent: bool) -> Result<Traced> {
    let body = &mb.body;
    if !tangent {
        return Ok(Traced::step(kernel::draft(body, picks, neutral, pull, angle)?, &[&mb.traced()]));
    }
    let d = section::direction(neutral, pull, angle).map_err(invalid)?;
    let mut faces = std::collections::BTreeSet::new();
    for &p in picks {
        faces.insert(crate::appearance::one_face_at(mb, p).map_err(|_| invalid("Pick inside a round face for tangent draft."))?);
    }
    let first = *faces.first().ok_or_else(|| invalid("Pick a round face for tangent draft."))?;
    let built = match kernel::face_surface(body, first) {
        Some(FaceSurface::Cylinder { origin, axis, .. }) => {
            let plane = section::cross_section(neutral, d, origin, axis.vec())
                .ok_or_else(|| invalid("For tangent draft, pull across the cylinder, perpendicular to its axis."))?;
            let mut prism = kernel::certified_prism_section(body, &plane)?
                .ok_or_else(|| invalid("Tangent draft needs a uniform extrusion with a convex outer profile of lines and circular arcs."))?;
            let tol = prism.tolerance.max(body.tolerance());
            let mut contacts = Vec::new();
            for face in faces {
                let Some(FaceSurface::Cylinder { origin, radius, .. }) = kernel::face_surface(body, face) else {
                    return Err(invalid("Pick only the outer cylindrical walls of the extrusion."));
                };
                let before = contacts.len();
                for contact in section::contacts(&prism.region.outer, plane.to_local(origin), radius, angle, tol) {
                    let point = contact.on_generator(&plane, prism.lo, prism.hi);
                    if body.point_lies_on_face(face, point, tol)?.is_some() {
                        contacts.push(contact);
                    }
                }
                if contacts.len() == before {
                    return Err(invalid("The picked wall has no outer reflect line above the neutral plane at this angle."));
                }
            }
            section::fill(&mut prism.region, &contacts, tol).map_err(invalid)?;
            kernel::extrude(&plane, &[prism.region], prism.lo, prism.hi)?
        }
        surface => {
            let (center, ring, radius) = match surface {
                Some(FaceSurface::Sphere { center, radius }) => (center, None, radius),
                Some(FaceSurface::Torus { center, axis, major, minor }) => (center, Some((axis.vec(), major)), minor),
                _ => return Err(invalid("For tangent draft pick a transverse cylindrical wall, a sphere or a ring torus.")),
            };
            // Only a closed shell entirely on this support is a full ball or ring.
            if !body.is_manifold_solid()? || !(0..body.face_count()).all(|i| kernel::face_surface(body, i) == surface) {
                return Err(invalid("Tangent draft needs a whole sphere or ring torus without cuts or other faces."));
            }
            let (plane, region) = section::meridian(neutral, d, center, ring, radius, angle, body.tolerance()).map_err(invalid)?;
            kernel::revolve(&plane, &[region], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU)?
        }
    };
    let mut bodies = built.into_iter();
    let result = bodies.next().ok_or_else(|| invalid("Tangent draft produced no solid."))?;
    if bodies.next().is_some() || !result.is_manifold_solid()? {
        return Err(invalid("The tangent walls must form a single closed solid."));
    }
    // The sweep's history names its profile segments, not faces of the old body.
    Ok(Traced::unnamed(result))
}
