//! Where the end of a screw crosses the periodic seam on a circular round's
//! inner land, the short old land edge at that seam no longer bounds the face.
use super::{replacement, surface, RoundedSeam};
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::surface::procedural_blend::{
    exact::{circle_round_torus, ExactClass},
    BlendRef,
};
use crate::surface::procedural_sweep::meridian_separator::controls_in_meridian;
use crate::surface::procedural_sweep::section_order::{parallel_cylinder_band, thread_cap_corner};
use crate::surface::procedural_sweep::ScrewMotion;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::seam_turn::control_points;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, Brep, FaceId, VertexId};
use solidcore_kernel::blend::fillet_section::interval::Ivl;

use super::super::{boxed, dot, round_end::terminal_round, subtract};

// The meridian may be rotated on a complete revolution, even if the
// topological face trims away part of it. An angular sector is not invariant
// under this rotation. The analytic angle is independent of the NURBS UV swap.
fn full_revolution(surface: &Surface) -> bool {
    let revolution = match surface.kind() {
        SurfaceKind::SurfOfRevolution(rev) => rev,
        SurfaceKind::Torus(torus) => torus.base(),
        _ => return false,
    };
    crate::geom::expansion::two_sum(revolution.end_angle_deg(), -revolution.start_angle_deg())
        == (360.0, 0.0)
}

fn seam_frame(origin: Vec3, axis: Vec3) -> Result<Axis2Placement> {
    let mut frame = Axis2Placement::IDENTITY;
    frame.set_step_canonical(origin, axis, Vec3::X)?;
    Ok(frame)
}

fn can_turn_group(
    b: &Brep,
    members: &[FaceId],
    moved: &[FaceId],
    targets: &[(FaceId, Surface)],
    origin: Vec3,
    axis: Vec3,
    at: VertexId,
) -> Result<bool> {
    let from = b.vertex(at)?.point - origin;
    let radial = (from - axis * from.dot(axis)).unitize()?;
    let normal = axis.cross(radial);
    let tol = b.tolerance();
    for &face in members {
        let Some(target) = replacement(targets, face) else {
            return Ok(false);
        };
        if !moved.contains(&face) || !full_revolution(surface(b, face)?) || !full_revolution(target)
        {
            return Ok(false);
        }
        // A periodic rim can already cross the opposite meridian. A vertex at
        // that meridian leaves no clearance for the new seam.
        for vertex in crate::topology::face::p4::vertices(b, face, None, false, None)? {
            let from = subtract(
                boxed(b.vertex(vertex)?.point.to_array()),
                boxed(origin.to_array()),
            );
            if dot(from, boxed(radial.to_array())).lo < 0.0
                && dot(from, boxed(normal.to_array())).mig() <= tol
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

pub(super) fn crossed(
    k: &Kernel,
    b: &Brep,
    moved: &[FaceId],
    targets: &[(FaceId, Surface)],
) -> Result<Option<RoundedSeam>> {
    // prepare_offset has already proved that all these flanks share one screw motion.
    let Some(axis) = targets
        .iter()
        .find_map(|(_, s)| s.kept_sweep()?.screw().map(ScrewMotion::axis))
    else {
        return Ok(None);
    };
    for &face in moved {
        let round = surface(b, face)?;
        if !matches!(round.procedural_blend(), Some(BlendRef::Exact {round,..}) if round.class()==ExactClass::Circle)
        {
            continue;
        }
        let Some((origin, round_axis, _, _)) = circle_round_torus(round)? else {
            continue;
        };
        if axis.cross(round_axis) != Vec3::ZERO {
            continue;
        }
        for seam in face_edges(b, face)? {
            if edge::faces(b, seam, None)?.as_slice() != [face] {
                continue;
            }
            let (Some(start), Some(end)) = edge::start_end_vertices(b, seam)? else {
                continue;
            };
            if start == end {
                continue;
            }
            for at in [start, end] {
                if inner_rail_crosses(k, b, targets, face, at, seam, [origin, axis])? {
                    let Some(group) = terminal_round(k, b, face, axis)? else {
                        continue;
                    };
                    if can_turn_group(b, &group.members, moved, targets, origin, axis, at)? {
                        return Ok(Some(RoundedSeam::Turn {
                            seam,
                            owner: face,
                            rounds: group.members,
                            frame: seam_frame(origin, axis)?,
                        }));
                    }
                }
            }
        }
    }
    Ok(None)
}

fn inner_rail_crosses(
    k: &Kernel,
    b: &Brep,
    targets: &[(FaceId, Surface)],
    round: FaceId,
    at: VertexId,
    seam: crate::topology::EdgeId,
    [origin, axis]: [Vec3; 2],
) -> Result<bool> {
    let neighbours = vertex::faces(b, at)?;
    let &[a, c] = neighbours.as_slice() else {
        return Ok(false);
    };
    let cylinder = if a == round {
        c
    } else if c == round {
        a
    } else {
        return Ok(false);
    };
    let (Some(moved_cylinder), Some(moved_round)) =
        (replacement(targets, cylinder), replacement(targets, round))
    else {
        return Ok(false);
    };
    let SurfaceKind::Cone(land) = moved_cylinder.kind() else {
        return Ok(false);
    };
    let tolerance = b.tolerance();
    let from = b.vertex(at)?.point - origin;
    let side = from.dot(axis);
    if side.abs() <= tolerance {
        return Ok(false);
    }
    let radial = from - axis * side;
    if radial.length() <= tolerance {
        return Ok(false);
    }
    let radial = radial.unitize()?;
    let across = axis.cross(radial);
    let Some(controls) = control_points(k, b, seam)? else {
        return Ok(false);
    };
    if !controls_in_meridian(&controls, [origin, axis, radial], 0.0, tolerance / 8.0) {
        return Ok(false);
    }
    let Some(section) = LandSection::on_round(land, moved_round, axis, radial, side, tolerance)?
    else {
        return Ok(false);
    };
    // Compare the old and moved endpoints on this half-meridian. A centred
    // screw/cylinder intersection changes its azimuth by 2 pi per pitch.
    for e in vertex::edges(b, at, None)? {
        let faces = edge::faces(b, e, None)?;
        if faces.len() != 2 || !faces.contains(&round) || !faces.contains(&cylinder) {
            continue;
        }
        let Some(other) = edge::other_vertex(b, e, Some(at))? else {
            continue;
        };
        let corner = vertex::faces(b, other)?;
        if corner.len() != 3 {
            continue;
        }
        let Some(wall) = corner
            .iter()
            .find_map(|f| replacement(targets, *f)?.kept_sweep())
        else {
            continue;
        };
        let Some(motion) = wall.screw() else { continue };
        let pitch = motion.pitch().abs();
        if motion.axis() != axis || pitch == 0.0 || wall.normal_offset_source().is_none() {
            continue;
        }
        let Some(coaxial) = parallel_cylinder_band(land, motion.origin(), axis, 0.0)? else {
            continue;
        };
        // Eight bounds a full turn in radians; multiplying by the cylinder radius
        // converts the screw's phase uncertainty into an arc-length bound.
        let error = section.height_error * coaxial.radius * Ivl::from(8.0) / Ivl::from(pitch);
        if !error.mag().is_finite() || error.mag() > tolerance / 8.0 {
            continue;
        }
        let Some(target) = crate::error::ignored(thread_cap_corner(
            k,
            wall,
            land,
            &section.plane,
            tolerance / 8.0,
        ))?
        .flatten() else {
            continue;
        };
        let old = subtract(
            boxed(b.vertex(other)?.point.to_array()),
            boxed(origin.to_array()),
        );
        let new = subtract(boxed(target.to_array()), boxed(section.centre.to_array()));
        let rise = dot(
            subtract(
                boxed(target.to_array()),
                boxed(b.vertex(other)?.point.to_array()),
            ),
            boxed(axis.to_array()),
        );
        if rise.mag() >= pitch * 0.5 {
            continue;
        }
        let a = dot(old, boxed(across.to_array()));
        let c = dot(new, boxed(across.to_array()));
        let uncertainty = Ivl::from(error.mag()) + Ivl::from(tolerance / 8.0);
        if dot(old, boxed(radial.to_array())).lo <= tolerance
            || dot(new, boxed(radial.to_array())).lo <= tolerance
            || !reaches_meridian(a, c, uncertainty, tolerance)
        {
            continue;
        }
        // Only the old short land arc can vanish at this meridian. A curve on
        // the complementary arc reaches the far half of the same cylinder.
        let Some(points) = control_points(k, b, e)? else {
            continue;
        };
        if !points.is_empty()
            && points.iter().all(|&point| {
                let from = subtract(boxed(point.to_array()), boxed(origin.to_array()));
                let side = dot(from, boxed(across.to_array()));
                dot(from, boxed(radial.to_array())).lo > tolerance
                    && (a.lo > tolerance && side.lo >= -tolerance
                        || a.hi < -tolerance && side.hi <= tolerance)
            })
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The axial level of a circular round at the radius of a parallel cylindrical
/// land. Where a reconstructed cylinder is slightly eccentric the intersection
/// occupies a narrow height interval. The plane represents its midpoint.
struct LandSection {
    centre: Vec3,
    plane: Axis2Placement,
    height_error: Ivl,
}

impl LandSection {
    fn on_round(
        land: &crate::surface::cone::Cone,
        round: &Surface,
        axis: Vec3,
        radial: Vec3,
        side: f64,
        tolerance: f64,
    ) -> Result<Option<Self>> {
        let Some((centre, normal, major, minor)) = circle_round_torus(round)? else {
            return Ok(None);
        };
        if normal.cross(axis) != Vec3::ZERO || major <= minor || minor <= 0.0 {
            return Ok(None);
        }
        let Some(band) = parallel_cylinder_band(land, centre, axis, tolerance / 64.0)? else {
            return Ok(None);
        };
        let dr = band.radius - Ivl::from(major);
        let z2 = Ivl::from(minor) * Ivl::from(minor) - dr * dr;
        if z2.lo <= 0.0 {
            return Ok(None);
        }
        let magnitude = z2.sqrt();
        if magnitude.lo <= tolerance {
            return Ok(None);
        }
        let height = if side > 0.0 {
            magnitude
        } else {
            Ivl::from(0.0) - magnitude
        };
        let plane = Axis2Placement::new(centre + axis * height.mid(), radial, axis.cross(radial));
        let level = dot(
            subtract(boxed(plane.origin().to_array()), boxed(centre.to_array())),
            boxed(axis.to_array()),
        );
        Ok(Some(Self {
            centre,
            plane,
            height_error: height - level,
        }))
    }
}

fn reaches_meridian(before: Ivl, after: Ivl, uncertainty: Ivl, tolerance: f64) -> bool {
    let meets = (Ivl::from(after.mag()) + uncertainty).hi <= tolerance;
    before.lo > tolerance && (after.hi < -tolerance || meets)
        || before.hi < -tolerance && (after.lo > tolerance || meets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_complete_revolution_can_be_recharted_in_either_uv_order() {
        use crate::geom::extent2d::Extent2d;
        use crate::surface::torus::{Torus, TorusOptions};

        let k = Kernel::default();
        for (arc, full) in [
            (180.0, false),
            (crate::geom::certified::next_down(360.0), false),
            (360.0, true),
        ] {
            let angles = Extent2d::from_bounds(0.0, 0.0, arc, 90.0);
            let mut s = Surface::from(
                Torus::create_canonical(
                    &k,
                    &Axis2Placement::IDENTITY,
                    5.0,
                    2.0,
                    TorusOptions::default(),
                    Some(&angles),
                )
                .unwrap(),
            );
            assert_eq!(full_revolution(&s), full);
            s.swap_uv(&k).unwrap();
            assert_eq!(full_revolution(&s), full);
        }
    }

    #[test]
    fn the_seam_turn_preserves_an_oblique_screw_axis() {
        let origin = Vec3::new(1.0, -4.0, 7.0);
        let direction = Vec3::new(2.0, 3.0, -1.0).unitize().unwrap();
        let frame = seam_frame(origin, direction).unwrap();
        assert_eq!(frame.origin(), origin);
        assert!(frame.x_axis().dot(direction).abs() <= 4.0 * f64::EPSILON);
        assert!(frame.y_axis().dot(direction).abs() <= 4.0 * f64::EPSILON);
        assert!((frame.z_axis() - direction).length() <= 4.0 * f64::EPSILON);
    }

    #[test]
    fn moving_to_or_across_a_seam_is_symmetric_and_requires_a_resolved_source_side() {
        let t = 1e-5;
        let err = Ivl::from(t / 4.0);
        for sign in [-1.0, 1.0] {
            let from = Ivl::from(sign * 0.1);
            assert!(reaches_meridian(from, Ivl::from(-sign * 0.02), err, t));
            assert!(reaches_meridian(from, Ivl::from(0.0), err, t));
            assert!(!reaches_meridian(from, Ivl::from(sign * 0.02), err, t));
            assert!(!reaches_meridian(from, Ivl::from(sign * t), err, t));
            assert!(!reaches_meridian(
                Ivl::from(sign * t),
                Ivl::from(0.0),
                err,
                t
            ));
        }
    }
}
