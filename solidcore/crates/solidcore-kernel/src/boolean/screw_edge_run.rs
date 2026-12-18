//! Not upstream (solid sweep's thread spike, 2026-12-15): a screw-swept wall that turns more
//! than half a turn about its screw axis along a common edge, read by the radial sector as
//! coincident with a face on a plane or a quadric, is refused ([`refuse_coincident_screw_wall`],
//! [`BooleanFailure::ScrewWallEdgeRun`]).
//!
//! **The case.** A screw sweep with joined walls (`sweep::screw::Walls::Joined`) makes each
//! B-spline wall one face across the half turns the fork's layout breaks it at, so a wall's
//! edges are helices of as many turns as the sweep. A fine thread's tooth (brep-bench's fine
//! thread with sharp crests, seen in one half-plane) has flanks that leave the root square to
//! the radius and part from the root's cylinder only as `4.5 φ² / 2`; fitted through 41 points,
//! cut from an annulus whose bore is that cylinder, each flank meets the bore along its helix
//! and stays within 1e-5 of it over a strip beside it.
//!
//! **What went wrong.** The merge classifies the faces on either side of a common edge by the
//! radial sector the face lies in (`find_radial_sector_between`). Along the flank's helix the
//! sector read the bore as coincident with the joined flank, and `faces_coincide` leaves faces
//! of two kinds to the sector (they can be tangent over a patch), so the bore took the
//! coincident class: one turn returned the annulus untouched, the tooth dropped, with no error
//! and a body the check passes (2e-3 off in volume); three, six and 22 turns returned bodies
//! 4.4e-3, 6.2e-3 and 8.7e-3 off, which the check passes too. Three quarters of a turn was
//! refused with an open loop, and with the annulus turned 1 radian about the axis the body
//! kept sliver faces along the edge that the check refuses (Face test 34). Measured against
//! the closed form, the same flank in half-turn faces is right at every length, and so is a
//! joined wall of half a turn (it is the same face), the flank fitted through 5 points, a flank
//! of a tangent circular arc of radius 0.058 and a straight flank: none of them is read as
//! coincident there.
//!
//! **The rule.** Where the sector gives a coincidence that `faces_coincide` lets through, and
//! one of the two faces is a screw-swept wall (a B-spline net keeping its screw definition) of a
//! freeform section (its profile a polynomial B-spline that is not straight: a straight or
//! rational section, a line, arc or conic, never reaches the rule: brep-bench's bars screwed
//! through a rod)
//! while the other lies on a plane or a quadric (a cone, cylinder, sphere or torus), the angle the wall's definition spans (its
//! first station to its last) is read. Past half a turn the Boolean is refused, naming the
//! angle. Half a turn and less, and every other coincidence, pass as before; a wall laid out in
//! half turns (`Walls::Pieces`) never reaches the rule, nor does a wall that lies on the partner's
//! surface over its face (its points at the quarters of its domain on it): a coil of an arc about
//! the axis sweeps a wall on the coaxial cylinder, a true coincidence the merge reads right
//! (a coil's flutes cut from a shaft's end). Nor does a wall's coincidence with a
//! surface of extrusion or revolution: a swept volume's screw prisms share their walls exactly,
//! a correct coincidence, and their walls along the axis are surfaces of extrusion
//! (`swept_volume`'s box and bar screwed through a rod).
//!
//! A wall whose section with a coaxial cylinder is the closed form
//! (`surface::procedural_sweep::cylinder_section`: straight or curved profiles crossing the
//! radius, a profile end on it) passes: the walls meet the cylinder along the exact helices, and
//! the joined fine tooth is cut right at every length. The rule stays the backstop for every
//! other pair, whose section the general intersection traced (a touch inside the profile, a
//! grazing crossing, a radial law, an axis off the cylinder's).
//!
//! What is not known: why the steps of the sector read the long joined wall as coincident
//! where they read its half-turn pieces apart. The rule refuses the case measured wrong; it
//! does not make it right.

use crate::error::boolean::BooleanFailure;
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::Point2;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::face::p2 as face;
use crate::topology::{Brep, FaceId};

const OP: &str = "boolean::screw_edge_run::refuse_coincident_screw_wall";

/// The most a screw-swept wall read as coincident may span about the screw's axis, radians:
/// half a turn, as the fork lays the walls out, with room for rounding.
pub const MOST_TURN: f64 = core::f64::consts::PI + 1e-6;

/// Refuses ([`BooleanFailure::ScrewWallEdgeRun`]) where face `pf` of `primary` and face `of`
/// of `other`, read as coincident at a common edge, are a screw-swept wall and a face on a
/// plane or a quadric (a cone, cylinder, sphere or torus), and the wall spans more than [`MOST_TURN`] about the screw's axis (module
/// docs).
///
/// # Errors
///
/// [`BooleanFailure::ScrewWallEdgeRun`]; those of the surface kind tests.
pub fn refuse_coincident_screw_wall(
    k: &Kernel,
    primary: &Brep,
    pf: FaceId,
    other: &Brep,
    of: FaceId,
    approx_tol_3d: f64,
) -> Result<()> {
    for (b, f, partner_b, partner) in [(primary, pf, other, of), (other, of, primary, pf)] {
        let Some(sweep) = face::surface(b, f)?.and_then(|s| s.kept_sweep()) else {
            continue;
        };
        if sweep.screw().is_none() {
            continue;
        }
        // only a freeform profile: a wall of a straight or rational (arc, conic) section is read
        // right where it touches the partner (the thread's straight and arc flanks above;
        // brep-bench's bars screwed through a rod, whose faces' walls touch the root cylinder
        // along a helix, built right before this rule refused them)
        let profile = sweep.profile();
        let tol = b.tolerance().max(partner_b.tolerance());
        if profile.is_rational()? || profile.is_line(9, tol)?.is_some() {
            continue;
        }
        let Some(partner_surface) = face::surface(partner_b, partner)? else {
            continue;
        };
        // a plane or a quadric only: a surface of extrusion or revolution may be another screw
        // wall's (a swept volume's prisms share their walls exactly) and coincide with it
        if !matches!(
            partner_surface.kind(),
            SurfaceKind::Plane(_)
                | SurfaceKind::Cone(_)
                | SurfaceKind::Sphere(_)
                | SurfaceKind::Torus(_)
        ) {
            continue;
        }
        // a wall that lies on the partner's surface (a coil of an arc about the axis lies on
        // the coaxial cylinder through it) coincides with it in truth: only a wall that leaves
        // it inside the face, read as coincident at the edge alone, is the case measured wrong
        let Some(wall) = face::surface(b, f)? else {
            continue;
        };
        if lies_on(
            k,
            wall,
            partner_surface,
            b.tolerance().max(partner_b.tolerance()),
        )? {
            continue;
        }
        // a wall whose section with the partner's cylinder is the closed form
        // (`surface::procedural_sweep::cylinder_section`) meets it along the exact helices the
        // merge reads right: only a section the general intersection traced is refused. The
        // section is asked as the face intersection asked it: over the two faces' UV domains, at
        // the tolerance the face pairs were intersected at (`approx_tol3d` of the intersector's)
        if crate::surface::procedural_sweep::cylinder_section::takes_closed_form(
            k,
            wall,
            &face::uv_domain(b, f)?,
            partner_surface,
            &face::uv_domain(partner_b, partner)?,
            crate::geom::tol::approx_tol3d(k, approx_tol_3d),
        )? {
            continue;
        }
        let turn = match (sweep.stations().first(), sweep.stations().last()) {
            (Some(a), Some(z)) => (z - a).abs(),
            _ => continue,
        };
        // a NaN span is refused too
        if !matches!(
            turn.partial_cmp(&MOST_TURN),
            Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
        ) {
            return Err(SolidError::boolean(
                OP,
                BooleanFailure::ScrewWallEdgeRun { turn },
            ));
        }
    }
    Ok(())
}

/// Whether `wall` lies on `partner` over its face: its points at the quarters of its natural
/// domain each within a hundred times `tolerance` of `partner` (the walls lie within their
/// sweep's tolerance of their screw surfaces, a thousandth of the pitch at most in the app).
///
/// # Errors
///
/// Those of the evaluations; a point that drops onto no point of `partner` is off it.
fn lies_on(k: &Kernel, wall: &Surface, partner: &Surface, tolerance: f64) -> Result<bool> {
    let domain = wall.natural_uv_domain_with_nurb(k)?;
    let band = 100.0 * tolerance;
    for fu in [0.25, 0.5, 0.75] {
        for fv in [0.25, 0.5, 0.75] {
            let uv = Point2::new(
                domain.u_min() + fu * (domain.u_max() - domain.u_min()),
                domain.v_min() + fv * (domain.v_max() - domain.v_min()),
            );
            let p = wall.evaluate_point(k, uv)?;
            // a point that drops onto no point of the partner is off it
            let on = match crate::query::api_queries::surface_closest_point(k, partner, p) {
                Ok(c) => c.closest.distance <= band,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => false,
            };
            if !on {
                return Ok(false);
            }
        }
    }
    Ok(true)
}
