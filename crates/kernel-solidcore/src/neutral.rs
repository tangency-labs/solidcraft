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
//! A round, chamfer, offset, ball patch or screw wall crosses as its net with its definition
//! beside it: the supports, the side of each it is on, the spine, the size and the section; the
//! surface and the distance; the centre and the radius; the profile and its screw. The net is the
//! record's to the bit, its points multiplied by their weights, and so are its pcurves.
//! [`write::definition`] is the place that knows such a face, [`define`] states it and
//! [`rebuild`] reads it. A varying round's ball at the spine's parameter t has the radius its law
//! has at that same t, and the round is the envelope of those balls. A definition read is the
//! kernel's only once the net is proved to be it over the whole of it ([`rebuild`], [`prove`]),
//! within a tolerance of the reader's own, whatever bound the model states. One that says too
//! little for solidcore, contradicts itself or is not its net leaves the face on that net, and is
//! named with the reason; so is a round or an offset made from one that is lost.
//!
//! Over the net's whole range along the spine, taken through the map, the spine and the law are
//! defined, and each support is defined where the section meets it. A closed curve or a surface
//! direction that is periodic is defined everywhere. Where that fails the definition is lost by
//! name; the net still builds the face. The spine's ends are not the edge's ends; the face's trims
//! say what is used. The writer makes the last pieces of solidcore's longer where they end short
//! of that ([`cover`]).
//!
//! What a face is, is known from its record on. A face the record holds on a net alone is written
//! as one, and what it was before cannot be told.
//!
//! What crosses as its geometry alone, named in [`NeutralBody::not_kept`] or
//! [`HandedOver::not_kept`]:
//! - a chamfer whose setbacks are held from the edge at each station, and a round whose ball
//!   stands off its two supports by different amounts: the model has no such size;
//! - an offset of a round, as read: the model states it and solidcore writes it, but the kernel
//!   does not read its own record of one back;
//! - the line a thread's flank was offset from: the wall crosses, with its profile as fitted;
//! - as read, a varying round swept by its balls' great circles and not their envelope, a chamfer
//!   without the sizes it was asked by or in a wedge too narrow to tell its offsets' sides, and a
//!   plane, cylinder, cone, sphere or torus held on a net: the record has none of them;
//! - a torus whose tube reaches its axis is its net; a traced intersection curve is the curve it
//!   is held on, within its tolerance; an extrusion read from a model is its exact spline.
//!
//! An edge the record holds on a NURBS form of its circle, ellipse or line crosses as that curve,
//! its interval stated on it; the form, with the interval and pcurves over it, does not, and each
//! such edge is named ([`FormParameters`](solidcraft_kernel_api::NotKeptReason::FormParameters)).
//! Its pcurves are then stated over the curve's own parameter or not at all.
//! An edge read on a net the model says is a circle, an ellipse or a line is on that curve where
//! the net is it all the way and runs along it one way, and is named the same way; else it is on
//! its net, and that is named. The same is so of every round face, revolution included: its NURBS form, its (u, v) box and its pcurves are made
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

mod cover;
mod define;
mod loose;
mod prove;
mod read;
mod rebuild;
mod starts;
pub(crate) mod write;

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
