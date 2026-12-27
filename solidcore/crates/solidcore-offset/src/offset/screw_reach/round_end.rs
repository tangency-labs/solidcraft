//! Exact circular rounding on the cylindrical land at the end of a screw.

use super::{boxed, dot, norm, subtract, Kernel, Result, Surface, SurfaceKind, Vec3};
use crate::geom::axis2_placement::Axis2Placement;
use crate::surface::procedural_blend::{exact::circle_round_torus, BlendRef};
use solidcore_kernel::blend::fillet_section::interval::box3::scale;
use solidcore_kernel::blend::fillet_section::interval::Ivl;
use solidcore_kernel::sort::btree_set_from;

fn cross(a: [Ivl; 3], b: [Ivl; 3]) -> [Ivl; 3] {
    let [x, y, z] = a;
    let [u, v, w] = b;
    [y * w - z * v, z * u - x * w, x * v - y * u]
}

fn cap_fit(
    plane: &Axis2Placement,
    centre: Vec3,
    axis: Vec3,
    signed_minor: f64,
    radius: f64,
    tolerance: f64,
) -> bool {
    let normal = cross(
        boxed(plane.x_axis().to_array()),
        boxed(plane.y_axis().to_array()),
    );
    let length = norm(normal);
    if !(length.lo > 0.0 && length.hi.is_finite()) {
        return false;
    }
    let [x, y, z] = subtract(boxed(centre.to_array()), boxed(plane.origin().to_array()));
    let [u, v, w] = boxed(axis.to_array());
    let height = Ivl::from(signed_minor);
    let from = [x + u * height, y + v * height, z + w * height];
    let disk = norm(cross(normal, boxed(axis.to_array()))) * Ivl::from(radius);
    let gap = (Ivl::from(dot(normal, from).mag()) + disk) / length;
    gap.hi < tolerance
}

/// Centre, axis and radius of the circle where this round meets the plane.
pub(in crate::offset) fn cap_contact(
    round: &Surface,
    plane: &Axis2Placement,
    tolerance: f64,
) -> Result<Option<(Vec3, Vec3, f64)>> {
    let Some((centre, axis, major, minor)) = circle_round_torus(round)? else {
        return Ok(None);
    };
    if !(major > minor && minor > tolerance) {
        return Ok(None);
    }
    let side = (plane.origin() - centre).dot(axis).signum();
    let height = side * minor;
    Ok(
        cap_fit(plane, centre, axis, height, major, tolerance).then_some((
            centre + axis * height,
            axis,
            major,
        )),
    )
}

/// The exact round has one terminal planar support and one cylindrical support.
/// Its planar support is not necessarily the face left at the end of the screw:
/// the thread may have cut or split the face after the fillet was created.
fn stored_supports(k: &Kernel, surface: &Surface) -> Result<Option<(Axis2Placement, f64)>> {
    let Some(BlendRef::Exact { round, .. }) = surface.procedural_blend() else {
        return Ok(None);
    };
    let [Some(a), Some(b)] = [round.support(0), round.support(1)] else {
        return Ok(None);
    };
    Ok(match (a.kind_with_nurb(k)?, b.kind_with_nurb(k)?) {
        (SurfaceKind::Plane(plane), SurfaceKind::Cone(cone))
        | (SurfaceKind::Cone(cone), SurfaceKind::Plane(plane))
            if cone.is_cylinder() =>
        {
            Some((*plane.position(), cone.canonical().radius))
        }
        _ => None,
    })
}

/// Keep a selected circular round on its selected or stationary terminal plane.
/// The exact offset contracts or expands the minor circle. Moving it axially
/// maintains tangency to the same cylindrical land while taking the terminal
/// plane of the requested operation. The circular support proof is preserved
/// by the rigid translation, including the round definition stored on the net.
/// The caller still has to certify the thread intersections and trim the result.
pub(super) fn offset_on_cap(
    k: &Kernel,
    round: &Surface,
    caps: [&Axis2Placement; 2],
    axis: Vec3,
    signed_distance: f64,
    tolerance: f64,
) -> Result<Option<Surface>> {
    let [before, target] = caps;
    let (Some((centre, round_axis, major, minor)), Some((stored, _))) =
        (circle_round_torus(round)?, stored_supports(k, round)?)
    else {
        return Ok(None);
    };
    if round_axis.dot(axis) == 0.0 || major <= minor {
        return Ok(None);
    }
    let side = (stored.origin() - centre).dot(round_axis).signum();
    if !cap_fit(&stored, centre, round_axis, side * minor, major, tolerance)
        || !cap_fit(before, centre, round_axis, side * minor, major, tolerance)
    {
        return Ok(None);
    }
    let Some(mut offset) = round.create_offset_surface(k, signed_distance, tolerance)? else {
        return Ok(None);
    };
    let Some((new_centre, new_axis, new_major, new_minor)) = circle_round_torus(&offset)? else {
        return Ok(None);
    };
    let orientation = new_axis.dot(round_axis);
    if orientation == 0.0 || new_major <= new_minor {
        return Ok(None);
    }
    let new_axis = new_axis * orientation.signum();
    let new_contact = new_centre + new_axis * (side * new_minor);
    let n = target.x_axis().cross(target.y_axis());
    let axial = n.dot(new_axis);
    if axial == 0.0 || !axial.is_finite() {
        return Ok(None);
    }
    let shift = n.dot(target.origin() - new_contact) / axial;
    if !shift.is_finite() {
        return Ok(None);
    }
    offset.transform(
        k,
        &Axis2Placement::new(new_axis * shift, Vec3::X, Vec3::Y),
        None,
    )?;
    let Some((translated, _, translated_major, translated_minor)) = circle_round_torus(&offset)?
    else {
        return Ok(None);
    };
    if !cap_fit(
        target,
        translated,
        new_axis,
        side * translated_minor,
        translated_major,
        tolerance,
    ) {
        return Ok(None);
    }
    Ok(Some(offset))
}

/// The split faces of one circular thread end and the plane on its terminal side.
pub(super) struct TerminalRound {
    pub members: Vec<crate::topology::FaceId>,
    pub cap: crate::topology::FaceId,
}

/// A screw cut can split the circular round so that a piece never meets the
/// end plane directly. Walk the actual boundary links on the same retained
/// circle to locate that plane. Refuse an ambiguous choice of terminal face.
pub(super) fn terminal_round(
    k: &Kernel,
    body: &crate::topology::Brep,
    start: crate::topology::FaceId,
    axis: Vec3,
) -> Result<Option<TerminalRound>> {
    use crate::topology::{edge, topology_traverser::face_edges};
    use std::collections::BTreeSet;

    let Some(initial) = body.face(start)?.surface.as_ref() else {
        return Ok(None);
    };
    let (Some((centre, round_axis, major, minor)), Some((stored, _))) =
        (circle_round_torus(initial)?, stored_supports(k, initial)?)
    else {
        return Ok(None);
    };
    if round_axis.dot(axis) == 0.0 || major <= minor {
        return Ok(None);
    }
    let side = (stored.origin() - centre).dot(round_axis).signum();
    let mut pending = vec![start];
    let mut seen = btree_set_from([start]);
    let mut members = Vec::new();
    let mut caps = BTreeSet::new();
    while let Some(face) = pending.pop() {
        k.check_cancelled("offset::screw_reach::round_end")?;
        members.push(face);
        for boundary in face_edges(body, face)? {
            for neighbour in edge::faces(body, boundary, None)? {
                if !seen.insert(neighbour) {
                    continue;
                }
                let Some(surface) = body.face(neighbour)?.surface.as_ref() else {
                    return Ok(None);
                };
                if let Some((other_centre, other_axis, other_major, other_minor)) =
                    circle_round_torus(surface)?
                {
                    if (centre, major, minor) == (other_centre, other_major, other_minor)
                        && (other_axis == round_axis || other_axis == -round_axis)
                    {
                        pending.push(neighbour);
                    }
                } else if let SurfaceKind::Plane(plane) = surface.kind_with_nurb(k)? {
                    if cap_fit(
                        plane.position(),
                        centre,
                        round_axis,
                        side * minor,
                        major,
                        body.tolerance(),
                    ) {
                        caps.insert(neighbour);
                    }
                }
            }
        }
    }
    Ok(match (caps.len(), caps.first()) {
        (1, Some(&cap)) => Some(TerminalRound { members, cap }),
        _ => None,
    })
}

use crate::surface::procedural_sweep::section_order::{unit_screw_axis, Affine, Flank};
use solidcore_kernel::blend::fillet_section::interval::sin_cos_certified;

#[derive(Clone, Copy)]
struct RoundTilt {
    cosine: Ivl,
    slope: Ivl,
}

pub(super) struct RoundMotion {
    height: Affine,
    major: Affine,
    minor: Affine,
    shift: Ivl,
    transverse_travel: Ivl,
    tilt: Option<RoundTilt>,
    axial_side: f64,
    inner_rail: bool,
}

fn between(before: Ivl, after: Ivl) -> Affine {
    Affine {
        origin: before,
        rate: after - before,
    }
}

/// A quarter-round ends at one of its two concentric cylinder rails.
fn inner_rail(cylinder: f64, major: f64, minor: f64, tolerance: f64) -> Option<bool> {
    let difference = Ivl::from(cylinder) - Ivl::from(major);
    let minor = Ivl::from(minor);
    if difference.lo > 0.0 && (difference - minor).mag() < tolerance {
        Some(false)
    } else if difference.hi < 0.0 && (difference + minor).mag() < tolerance {
        Some(true)
    } else {
        None
    }
}

impl RoundMotion {
    /// A finite terminal circle moving on a shared screw-axis direction.
    /// Keep the recorded centres and bound their transverse discrepancy rather
    /// than snapping their values onto the axis.
    pub(super) fn from_surfaces(
        k: &Kernel,
        old: &Surface,
        new: &Surface,
        origin: Vec3,
        axis: Vec3,
        tolerance: f64,
    ) -> Result<Option<Self>> {
        let (Some((a, ka, ma, ra)), Some((b, kb, mb, rb))) =
            (circle_round_torus(old)?, circle_round_torus(new)?)
        else {
            return Ok(None);
        };
        let (Some((ca, cylinder_a)), Some((cb, cylinder_b))) =
            (stored_supports(k, old)?, stored_supports(k, new)?)
        else {
            return Ok(None);
        };
        // A coordinate direction proves parallelism even when reading the
        // two rounds yields different scales. Otherwise the two retained
        // round axes must agree, up to orientation, throughout the move.
        let cardinal = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z].contains(&axis)
            && [ka, kb]
                .into_iter()
                .all(|k| k.cross(axis) == Vec3::ZERO && k.dot(axis) != 0.0);
        if !cardinal && ((kb != ka && kb != -ka) || ka.dot(axis) == 0.0) {
            return Ok(None);
        }
        let torus_axis = if cardinal {
            axis
        } else {
            ka * ka.dot(axis).signum()
        };
        let side = (ca.origin() - a).dot(torus_axis).signum();
        if !cap_fit(&ca, a, torus_axis, side * ra, ma, tolerance)
            || !cap_fit(&cb, b, torus_axis, side * rb, mb, tolerance)
        {
            return Ok(None);
        }
        let axis_box = unit_screw_axis(axis)?;
        let qa = subtract(boxed(a.to_array()), boxed(origin.to_array()));
        let qb = subtract(boxed(b.to_array()), boxed(origin.to_array()));
        let movement = subtract(boxed(b.to_array()), boxed(a.to_array()));
        let (height, shift, transverse_travel, tilt) = if torus_axis == axis {
            (
                between(dot(qa, axis_box), dot(qb, axis_box)),
                norm(cross(qa, axis_box)).hull(norm(cross(qb, axis_box))),
                norm(cross(movement, axis_box)),
                None,
            )
        } else {
            let k = axis_box;
            let t = unit_screw_axis(torus_axis)?;
            let cosine = dot(t, k);
            if cosine.lo <= 0.0 || !cosine.is_finite() {
                return Ok(None);
            }
            let slope = Ivl::from((norm(cross(t, k)) / cosine).hi);
            let axial_level = |q| dot(t, q) / cosine;
            // Project along the screw axis onto the torus's transverse plane.
            let transverse = |q| subtract(q, scale(k, axial_level(q)));
            (
                between(axial_level(qa), axial_level(qb)),
                norm(transverse(qa)).hull(norm(transverse(qb))),
                norm(transverse(movement)),
                Some(RoundTilt { cosine, slope }),
            )
        };
        if !(shift.hi < tolerance && ra > tolerance && rb > tolerance && ma > ra && mb > rb) {
            return Ok(None);
        }
        let (Some(inner_a), Some(inner_b)) = (
            inner_rail(cylinder_a, ma, ra, tolerance),
            inner_rail(cylinder_b, mb, rb, tolerance),
        ) else {
            return Ok(None);
        };
        if inner_a != inner_b {
            return Ok(None);
        }
        Ok(Some(Self {
            height,
            major: between(Ivl::from(ma), Ivl::from(mb)),
            minor: between(Ivl::from(ra), Ivl::from(rb)),
            shift: Ivl::from(shift.hi),
            transverse_travel: Ivl::from(transverse_travel.hi),
            tilt,
            axial_side: side,
            inner_rail: inner_a,
        }))
    }

    /// Height bounds for the occupied quadrant of a rounded thread end. The
    /// adjacent crest land and disk have to be proved at its two tangent rails.
    pub(super) fn slab(&self) -> Ivl {
        let family = Ivl::new(0.0, 1.0);
        let minor = self.minor.at(family);
        let height = minor * Ivl::new(0.0, 1.0).mul_f64(self.axial_side);
        let Some(tilt) = self.tilt else {
            return self.height.at(family) + height;
        };
        let radius = self.major.at(family) + minor + self.shift + minor * tilt.slope;
        let skew = (tilt.slope * radius).hi;
        self.height.at(family) + height / tilt.cosine + Ivl::new(-skew, skew)
    }

    fn slanted_crossing(
        &self,
        flank: &Flank,
        rise: Ivl,
        pad: f64,
        [sin, radial]: [Ivl; 2],
        tilt: RoundTilt,
    ) -> Result<(f64, f64)> {
        let family = Ivl::new(0.0, 1.0);
        let initial = self.major.origin + self.minor.origin * radial;
        let circle_rate = self.major.rate + self.minor.rate * radial;
        let circle = initial + circle_rate * family;
        let minimum = Ivl::from(circle.lo);
        let slice = sin.mul_f64(self.axial_side);

        // At fixed meridian, the torus is a circle of radius R. A screw ray
        // projected into that circle's plane has directional scale in
        // [1, sqrt(1 + slope²)], and its centre displacement is bounded by
        // the projected torus centre plus the meridian's own axial travel.
        let shift = self.shift + tilt.slope * Ivl::from((self.minor.at(family) * slice).mag());
        if shift.hi >= circle.lo || !circle.is_finite() {
            return Err(super::bad("slanted round does not surround the screw axis"));
        }
        let scale = (Ivl::from(1.0) + tilt.slope.square()).sqrt();
        let disc = (minimum.square() - shift.square()).sqrt();
        let gain = Ivl::new((Ivl::from(1.0) / scale).lo, (minimum / disc).hi);
        let centre_rate =
            self.transverse_travel + tilt.slope * Ivl::from((self.minor.rate * slice).mag());
        let centre_effect = (centre_rate * gain).hi;
        let rho = Affine {
            origin: (initial + Ivl::new(-shift.hi, shift.hi)) / Ivl::new(1.0, scale.hi),
            rate: gain * circle_rate + Ivl::new(-centre_effect, centre_effect),
        };
        let radius = Ivl::from((circle + shift).hi);
        // The mixed term between a projected ray and its tangent is bounded by slope².
        let radius_by_angle = radius * (shift * scale + radius * tilt.slope.square()) / disc;
        let domain = flank.domain([rho; 2], family, pad)?;
        let root = flank.inverse(domain, rho, family)?;

        // The circle's world height is z(lambda) - rho * m(phi), with
        // |m| and |m'| <= slope. The flank height is G(rho,lambda) + rise * phi.
        let z_rate = Ivl::from((self.height.rate + self.minor.rate * slice / tilt.cosine).mag());
        let lower = Ivl::from(rise.mig())
            - (Ivl::from(root.height_by_radius.mag()) + tilt.slope) * radius_by_angle
            - radius * tilt.slope;
        if lower.lo <= 0.0 || !lower.is_finite() {
            return Err(super::bad(
                "slanted round crossing is not proved transverse",
            ));
        }
        let at_fixed_angle = z_rate + tilt.slope * Ivl::from(rho.rate.mag());
        let angle = (at_fixed_angle + Ivl::from(root.height_rate.mag())) / lower;
        let height = at_fixed_angle + tilt.slope * (radius_by_angle + radius) * angle;
        if !angle.is_finite() || !height.is_finite() {
            return Err(super::bad("slanted round crossing motion is unbounded"));
        }
        Ok((height.hi, angle.hi))
    }

    /// Bound the traced intersection in each meridian cell. At a fixed
    /// meridian angle, the point on the screw flank must satisfy
    /// G(rho(phi,lambda),lambda) + h*phi = z(lambda).
    /// The lower bound on its angular derivative proves a unique turn angle.
    /// Returns bounds on the axial travel and the travel in screw angle.
    pub(super) fn crossing_travel(&self, flank: &Flank, rise: Ivl, pad: f64) -> Result<(f64, f64)> {
        let family = Ivl::new(0.0, 1.0);
        let quarter = Ivl::checked(std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2);
        let mut travel_axial: f64 = 0.0;
        let mut travel_turn: f64 = 0.0;
        for cell in 0..32_u32 {
            let theta = Ivl::new(f64::from(cell), f64::from(cell + 1)) * quarter / Ivl::from(32.0);
            let (sin, cos) = sin_cos_certified(theta);
            let radial = if self.inner_rail {
                Ivl::new(-cos.hi, -cos.lo)
            } else {
                cos
            };
            if let Some(tilt) = self.tilt {
                let (axial, turn) = self.slanted_crossing(flank, rise, pad, [sin, radial], tilt)?;
                travel_axial = travel_axial.max(axial);
                travel_turn = travel_turn.max(turn);
                continue;
            }
            let initial = self.major.origin + self.minor.origin * radial;
            let circle_rate = self.major.rate + self.minor.rate * radial;
            let circle = initial + circle_rate * family;
            let min_radius = Ivl::from(circle.lo);
            if circle.lo <= self.shift.hi || !circle.hi.is_finite() {
                return Err(super::bad("rounded screw end does not surround its axis"));
            }
            // Along a ray the radius is q·e + sqrt(R²-|q|²+(q·e)²).
            // The terms below bound its derivative in circle radius, azimuth
            // and movement of the transverse centre independently.
            let root = (min_radius * min_radius - self.shift * self.shift).sqrt();
            let gain = Ivl::new(1.0, (min_radius / root).hi);
            let q_rate =
                (self.transverse_travel * (Ivl::from(1.0) + Ivl::from(2.0) * self.shift / root)).hi;
            let angle_rate = self.shift * (Ivl::from(1.0) + self.shift / root);
            let rho = Affine {
                origin: initial + Ivl::new(-self.shift.hi, self.shift.hi),
                rate: gain * circle_rate + Ivl::new(-q_rate, q_rate),
            };
            let domain = flank.domain([rho; 2], family, pad)?;
            let root = flank.inverse(domain, rho, family)?;
            let lower = Ivl::from(rise.mig()) - Ivl::from(root.height_by_radius.mag()) * angle_rate;
            if lower.lo <= 0.0 || !lower.lo.is_finite() {
                return Err(super::bad(
                    "rounded screw end crossing is not proved transverse",
                ));
            }
            let z_rate = (self.height.rate + self.minor.rate * sin.mul_f64(self.axial_side)).mag();
            let angle = (Ivl::from(z_rate) + Ivl::from(root.height_rate.mag())) / lower;
            travel_axial = travel_axial.max(z_rate);
            travel_turn = travel_turn.max(angle.hi);
        }
        Ok((travel_axial, travel_turn))
    }
}

#[cfg(test)]
mod tests {
    use super::inner_rail;

    #[test]
    fn rounded_thread_uses_the_cylinder_on_the_occupied_side() {
        let tolerance = 1e-8;
        assert_eq!(inner_rail(7.0, 5.0, 2.0, tolerance), Some(false));
        assert_eq!(inner_rail(3.0, 5.0, 2.0, tolerance), Some(true));
        assert_eq!(inner_rail(5.0, 5.0, 2.0, tolerance), None);
        assert_eq!(inner_rail(7.0 + 2.0 * tolerance, 5.0, 2.0, tolerance), None);
    }
}
