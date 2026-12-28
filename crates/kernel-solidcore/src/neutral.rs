//! Bodies to and from scx's neutral model ([`solidcraft_kernel_api::neutral`]): how a body
//! solidcore made crosses to another kernel, and how another kernel's body comes to solidcore
//! (`solidcraft_kernel_api::handover`).
//!
//! What crosses exactly, both ways: planes, cylinders, cones, spheres, ring tori, NURBS and
//! revolutions; lines, circles, ellipses, polylines and NURBS curves; solids with their voids,
//! several solids, sheets; wire edges, beside faces or in shells of their own, and free vertices;
//! each vertex's and edge's tolerance, and a face's where its net stands
//! farther off its definition than the body's tolerance. Pcurves cross where the model's chart is
//! the record's own (u, v) up to an affine map: on planes and NURBS surfaces.
//!
//! What crosses as its geometry alone, named in [`NeutralBody::not_kept`] or
//! [`HandedOver::not_kept`]: a round, chamfer, offset, ball patch or screw wall is its net (the
//! model has no definition for one: [`write::definition`] is the place that knows them); a torus
//! whose tube reaches its axis is its net; a traced intersection curve is the curve it is held on,
//! within its tolerance. An extrusion read from a model is its exact spline, the record having no
//! such kind.
//!
//! An edge the record holds on a NURBS form of its circle, ellipse or line crosses as that curve,
//! its interval stated on it; the form, with the interval and pcurves over it, does not, the model
//! having no curve on a form, and each such edge is named
//! ([`FormParameters`](solidcraft_kernel_api::NotKeptReason::FormParameters)). The same is so of
//! every round face, revolution included: its NURBS form, its (u, v) box and its pcurves are made
//! again by the reader. That is always so of these kinds, so the faces are not listed one by one.
//!
//! What this crossing cannot name, because the record it starts from already holds no definition
//! of it: weld-bead foot blends, section blends, blend corners and drafted faces are nets there,
//! and a round whose net is exactly a plane, cylinder, cone, sphere, torus or ball patch is that
//! surface. They cross as what the record says they are.
//!
//! Wire edges and free vertices in a solid's material cross with that solid; the others are written
//! as a wire body and a general one. A free vertex has no id at this seam, which names faces and
//! edges; it is in the model with its place and tolerance. A model with no face at all is refused:
//! a [`Body`](crate::Body) has at least one (`solid_record`), though the record could hold it. So
//! is a wire edge without its parameters on a curve that is not a line.
//!
//! [`HandedOver::not_kept`]: solidcraft_kernel_api::HandedOver::not_kept
//! [`NeutralBody::not_kept`]: solidcraft_kernel_api::NeutralBody::not_kept

mod loose;
mod read;
mod write;

pub use read::from_neutral;
pub use write::to_neutral;

type P3 = [f64; 3];

fn dot(a: P3, b: P3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: P3, b: P3) -> P3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn sub(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// `a + t b`.
fn along(a: P3, b: P3, t: f64) -> P3 {
    [a[0] + t * b[0], a[1] + t * b[1], a[2] + t * b[2]]
}

/// `a` at length 1; `None` for one of no length or not finite.
fn unit(a: P3) -> Option<P3> {
    // Scaled by its largest part first, so the squares neither overflow nor vanish.
    let most = a.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    if !(most > 0.0 && most.is_finite()) {
        return None;
    }
    let b = a.map(|x| x / most);
    let n = dot(b, b).sqrt();
    (n.is_finite() && n > 0.0).then(|| b.map(|x| x / n))
}

#[cfg(test)]
mod tests;
