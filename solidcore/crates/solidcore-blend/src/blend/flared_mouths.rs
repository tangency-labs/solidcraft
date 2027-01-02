//! Whether a concave blend was cut by a countersink's cone run on past the face it opens on.
//!
//! Not upstream (tangency-labs/solidcraft#40756). A blend that adds material at the foot of a wall
//! is cut off where a hole in the wall or in the floor crosses its contact line. The blend meets
//! the hole's own wall there, run on out of the face. The wall of a drilled hole runs straight out,
//! and so the opening through the blend is the hole's mouth, as it is where the hole is made after
//! the blend. The wall of a countersink is a cone that widens towards the face: run on out of it, it
//! goes on widening and takes more of the blend than the mouth.
//!
//! [`flared_mouths`] reads those cones beside a flat face, and [`runs_on`] whether a blended body has
//! one of them past the face. An application then makes the blend with the face carried on
//! ([`crate::blend::carried_face`]), where the opening is the mouth itself.

use crate::blend::carried_face::{run_on_in_plane, wall_support, CarriedFace, SQUARE};
use crate::math::det;
use crate::surface::implicit::AnalyticSupport;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edge;
use crate::topology::face::p4 as face_p4;
use crate::{Brep, Kernel, Point3, Result, Vec3};

/// The cone of a countersink that opens on a flat face, square to it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlaredMouth {
    /// Where the cone's axis meets the face's plane.
    pub middle: Point3,
    /// The face's outward unit normal, the way the cone widens.
    pub up: Vec3,
    /// The cone's radius in the plane.
    pub radius: f64,
    /// How much wider it is for each unit out of the face.
    pub flare: f64,
}

impl FlaredMouth {
    /// How far `p` stands out of the face, and how far it lies off the cone, square to its axis.
    fn place(&self, p: Point3) -> (f64, f64) {
        let d = p - self.middle;
        let out = d.dot(self.up);
        let from_axis = (d - self.up * out).length();
        (out, (from_axis - (self.radius + self.flare * out)).abs())
    }
}

/// How far from its edge a chamfer reaches along the further of its two faces that takes `distance`
/// along one and stands at `angle` (in radians) to it. The angle between the faces is read off
/// `contact`, how far from the edge a round of `radius` touches them ([`CarriedFace::contact`]).
/// `None` where the chamfer never meets the other face.
#[must_use]
pub fn chamfer_reaches(contact: f64, radius: f64, distance: f64, angle: f64) -> Option<f64> {
    // the law of sines in the section: the angle at the other contact is what the turn between the
    // faces' normals leaves
    let left = 2.0 * det::atan2(contact, radius) - angle;
    let other = distance * det::sin(angle) / det::sin(left);
    (left > 0.0 && other.is_finite() && other > 0.0).then(|| distance.max(other))
}

/// How many points of an edge [`runs_on`] looks at, its ends left out: the opening's edge starts and
/// ends on the face where the contact line crosses the mouth.
const LOOKS: u32 = 8;

/// How many times a body's tolerance an edge may lie off a countersink's cone and still run on it, and
/// how many it must stand out of the face.
const ON_CONE: f64 = 10.0;

/// Whether a face of `b` may lie on a cone: one that is a cone, or a net that may be one. Quick, to
/// leave out the many bodies without.
///
/// # Errors
/// A face that is not the body's.
pub fn may_have_cones(b: &Brep) -> Result<bool> {
    for &f in b.face_list() {
        let kind = b.face(f)?.surface.as_ref().map(Surface::kind);
        if match kind {
            Some(SurfaceKind::Cone(cone)) => !cone.cylinder,
            Some(SurfaceKind::BSpline(_)) => true,
            _ => false,
        } {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The cones that open on the face of `c` and on what it runs on into in its plane, each widening
/// towards the face about an axis square to it, whose mouth reaches nearer to the edge than the blend's
/// contact line ([`CarriedFace::contact`]). One that leans has no such mouth and is left out.
///
/// # Errors
/// The evaluators' and the topology queries' errors.
pub fn flared_mouths(k: &Kernel, b: &mut Brep, c: &CarriedFace) -> Result<Vec<FlaredMouth>> {
    let up = c.along.cross(c.across);
    let mut out: Vec<FlaredMouth> = Vec::new();
    for face in run_on_in_plane(k, b, c)? {
        for e in face_p4::edges(b, face, None, false, None)? {
            for wall in edge::faces(b, e, None)? {
                if wall == face {
                    continue;
                }
                let Some(AnalyticSupport::Cone {
                    placement,
                    base_radius,
                    semi_angle_deg,
                }) = wall_support(k, b, wall)?
                else {
                    continue;
                };
                let axis = placement.z_axis();
                if axis.cross(up).length() > SQUARE {
                    continue;
                }
                let height = (c.origin - placement.origin()).dot(axis);
                let slope = det::tan(semi_angle_deg.to_radians());
                let mouth = FlaredMouth {
                    middle: placement.origin() + axis * height,
                    up,
                    radius: base_radius + slope * height,
                    flare: if axis.dot(up) < 0.0 { -slope } else { slope },
                };
                let from_edge = (mouth.middle - c.origin).dot(c.across).abs();
                let [contact, _] = c.contact;
                if mouth.flare > 0.0
                    && mouth.radius > 0.0
                    && from_edge < contact + mouth.radius
                    && !out.contains(&mouth)
                {
                    out.push(mouth);
                }
            }
        }
    }
    Ok(out)
}

/// Whether an edge of `b` runs along one of the cones `mouths` out of the face it opens on: `b` is a
/// body whose blend that cone cut.
///
/// # Errors
/// The evaluators' and the topology queries' errors.
pub fn runs_on(k: &Kernel, b: &Brep, mouths: &[FlaredMouth]) -> Result<bool> {
    let tol = ON_CONE * b.tolerance();
    if mouths.is_empty() {
        return Ok(false);
    }
    for &e in b.edge_list() {
        let Some(curve) = b.edge(e)?.curve.as_ref() else {
            continue;
        };
        let span = edge::interval(b, e)?;
        let mut points = Vec::new();
        for i in 1..=LOOKS {
            let t = f64::from(i) / f64::from(LOOKS + 1);
            points.push(curve.evaluate_point(k, span.evaluate(t))?);
        }
        let along = |m: &FlaredMouth| {
            let mut places = points.iter().map(|&p| m.place(p));
            places.all(|(out, off)| out > tol && off <= tol)
        };
        if mouths.iter().any(along) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chamfer of 2 along one of two faces at a right angle: at 45 degrees it takes 2 of the other
    /// too, at 60 degrees `2 tan 60°`, and at 30 degrees less than the 2 it starts with. At 90 degrees
    /// it runs along the other face and never meets it.
    #[test]
    fn a_chamfer_by_an_angle_reaches_as_far_as_its_triangle() {
        // a round of radius 5 touches faces at a right angle 5 from their edge
        let far = |degrees: f64| chamfer_reaches(5.0, 5.0, 2.0, degrees.to_radians());
        for (degrees, reach) in [(45.0, 2.0), (60.0, 2.0 * 3.0_f64.sqrt()), (30.0, 2.0)] {
            assert!((far(degrees).unwrap() - reach).abs() < 1e-12, "{degrees}");
        }
        assert_eq!(far(90.5), None);
    }

    /// A countersink of radius 3 at its mouth that widens 1 for each 1 out: 2 out of the face its cone
    /// has a radius of 5, and the mouth's own column 3.
    #[test]
    fn a_point_is_on_the_cone_or_on_the_column() {
        let mouth = FlaredMouth {
            middle: Vec3::new(1.0, 0.0, 0.0),
            up: Vec3::new(0.0, 0.0, 1.0),
            radius: 3.0,
            flare: 1.0,
        };
        assert_eq!(mouth.place(Vec3::new(6.0, 0.0, 2.0)), (2.0, 0.0));
        assert_eq!(mouth.place(Vec3::new(4.0, 0.0, 2.0)), (2.0, 2.0));
    }
}
