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
//! one of the two faces is a screw-swept wall (a B-spline net keeping its screw definition)
//! while the other lies on a plane or a quadric (a cone, cylinder, sphere or torus), the angle the wall's definition spans (its
//! first station to its last) is read. Past half a turn the Boolean is refused, naming the
//! angle. Half a turn and less, and every other coincidence, pass as before; a wall laid out in
//! half turns (`Walls::Pieces`) never reaches the rule. Nor does a wall's coincidence with a
//! surface of extrusion or revolution: a swept volume's screw prisms share their walls exactly,
//! a correct coincidence, and their walls along the axis are surfaces of extrusion
//! (`swept_volume`'s box and bar screwed through a rod).
//!
//! What is not known: why the steps of the sector read the long joined wall as coincident
//! where they read its half-turn pieces apart. The rule refuses the case measured wrong; it
//! does not make it right.

use crate::error::boolean::BooleanFailure;
use crate::error::{Result, SolidError};
use crate::surface::surface::SurfaceKind;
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
    primary: &Brep,
    pf: FaceId,
    other: &Brep,
    of: FaceId,
) -> Result<()> {
    for (b, f, partner_b, partner) in [(primary, pf, other, of), (other, of, primary, pf)] {
        let Some(sweep) = face::surface(b, f)?.and_then(|s| s.kept_sweep()) else {
            continue;
        };
        if sweep.screw().is_none() {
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
