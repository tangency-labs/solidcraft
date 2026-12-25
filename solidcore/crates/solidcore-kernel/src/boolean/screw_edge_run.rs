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
//! freeform section (read from its control points: a line, every control point on the chord,
//! or an arc of one circle, a rational quadratic whose spans are circular, never reaches the
//! rule, but for the circle of the next paragraph: brep-bench's bars screwed through a rod;
//! any other curve does, whatever its weights)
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
//! A circle in a plane square to the screw axis (a round wire, or a disc ramped along a groove)
//! reaches the rule where the partner's body has a freeform face of its own. A disc as wide as
//! a screwed groove touches the groove's corners, helices the body already has, and its cut
//! came back untouched or with a wrong volume (#23570, #37975). A body of planes, quadrics and
//! surfaces of extrusion or revolution alone has no such edge: a wire coiled within 2e-5 of
//! touching a rod or a bore on its axis is combined with it right (#37611).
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
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::math::{NOW, NOZ};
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
        let Some(motion) = sweep.screw() else {
            continue;
        };
        // only a freeform profile: a wall of a straight or circular section is read right where
        // it touches the partner (the thread's straight and arc flanks above; brep-bench's bars
        // screwed through a rod, whose faces' walls touch the root cylinder along a helix, built
        // right before this rule refused them). Read from the geometry, not the storage: a
        // freeform section stored with weights still reaches the rule
        let tol = b.tolerance().max(partner_b.tolerance());
        if section_is_straight_or_circular(sweep.profile(), tol)?
            && !(section_is_bent_square_to_axis(sweep.profile(), motion.axis(), tol)?
                && has_freeform_face(partner_b)?)
        {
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

/// Whether a section read as a line or an arc of one circle
/// ([`section_is_straight_or_circular`]) is an arc in a plane square to the screw axis.
///
/// # Errors
///
/// Those of reading the curve's control points.
fn section_is_bent_square_to_axis(profile: &BSplineCurve, axis: Vec3, tol: f64) -> Result<bool> {
    let (points, _) = profile.control_polygon()?;
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
        return Ok(false);
    };
    let chord = last - first;
    let length = chord.length();
    if length > tol {
        let unit = chord * (1.0 / length);
        if points.iter().all(|&p| {
            let d = p - first;
            (d - unit * d.dot(unit)).length() <= tol
        }) {
            return Ok(false);
        }
    }
    let normal = points
        .get(1)
        .zip(points.get(2))
        .map(|(&b, &c)| (b - first).cross(c - first))
        .unwrap_or_default();
    Ok(crate::surface::procedural_sweep::section_plane_is_square_to_axis(normal, axis))
}

/// Whether `b` has a face on none of a plane, a quadric and a surface of extrusion or
/// revolution: a screw-swept wall, or one that lost its definition on import, is a B-spline.
///
/// # Errors
///
/// A dangling face.
fn has_freeform_face(b: &Brep) -> Result<bool> {
    for f in b.faces().ids() {
        if let Some(s) = face::surface(b, f)? {
            if !matches!(
                s.kind(),
                SurfaceKind::Plane(_)
                    | SurfaceKind::Cone(_)
                    | SurfaceKind::Sphere(_)
                    | SurfaceKind::Torus(_)
                    | SurfaceKind::SurfOfExtrusion(_)
                    | SurfaceKind::SurfOfRevolution(_)
            ) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether the screw section `profile` is a line or an arc of one circle, read from its control
/// points, so that its wall is passed by the rule (module docs). Every control point within `tol`
/// of the chord of its ends is a line: with positive weights the curve lies in its control
/// points' convex hull, so the whole curve lies within `tol` of the chord, not only sampled
/// points. An arc is a rational quadratic whose Bézier spans (interior knots of multiplicity
/// two, so each span is three control points) are each a circular arc in standard form (legs
/// equal, middle weight the cosine of the leg's angle to the chord), all on one circle (centres,
/// radii and planes within `tol`). A conic other than a circle, a polynomial curve that is not
/// straight, and any weighted curve that is neither, whatever its weights, are freeform here.
///
/// # Errors
///
/// Those of reading the curve's control points, degree and knots.
fn section_is_straight_or_circular(profile: &BSplineCurve, tol: f64) -> Result<bool> {
    let cpts = profile.control_points()?;
    let mut points = Vec::new();
    let mut weights = Vec::new();
    for c in cpts {
        let z = if c.z == NOZ { 0.0 } else { c.z };
        let (p, w) = if c.w == NOW {
            (Vec3::new(c.x, c.y, z), 1.0)
        } else {
            (Vec3::new(c.x / c.w, c.y / c.w, z / c.w), c.w)
        };
        let finite = w.is_finite() && p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
        if !finite || w.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
            return Ok(false);
        }
        points.push(p);
        weights.push(w);
    }
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
        return Ok(false);
    };
    // a line: every control point within tol of the chord (the convex hull holds the curve)
    let chord = last - first;
    let chord_len = chord.length();
    if chord_len > tol {
        let unit = chord * (1.0 / chord_len);
        if points.iter().all(|&p| {
            let d = p - first;
            (d - unit * d.dot(unit)).length() <= tol
        }) {
            return Ok(true);
        }
    }
    // an arc of one circle: a rational quadratic of Bézier spans
    if profile.degree()? != 2 || profile.is_polynomial()? {
        return Ok(false);
    }
    let (_, mult) = profile.knots(None)?;
    if mult.len() < 2 || mult.iter().skip(1).take(mult.len() - 2).any(|&m| m != 2) {
        return Ok(false);
    }
    let spans = mult.len() - 1;
    if points.len() != 2 * spans + 1 {
        return Ok(false);
    }
    let mut circle: Option<(Point3, f64, Vec3)> = None;
    for (p, ws) in points
        .windows(3)
        .step_by(2)
        .zip(weights.windows(3).step_by(2))
    {
        let (&[p0, p1, p2], &[w0, w1, w2]) = (p, ws) else {
            return Ok(false);
        };
        let w = w1 / (w0 * w2).sqrt();
        let Some(span) = circular_span(p0, p1, p2, w, tol) else {
            return Ok(false);
        };
        match circle {
            None => circle = Some(span),
            Some((centre, radius, normal)) => {
                if (span.0 - centre).length() > tol
                    || (span.1 - radius).abs() > tol
                    || span.2.cross(normal).length() * radius > tol
                {
                    return Ok(false);
                }
            }
        }
    }
    Ok(circle.is_some())
}

/// The circle (centre, radius, unit normal) of the rational quadratic Bézier span `p0`, `p1`,
/// `p2` with middle weight `w` in standard form (end weights one), when it is a circular arc
/// within `tol`: its legs equal, and `w` the cosine of the angle `a` between a leg and the chord
/// (the arc is tangent to the legs at its ends, so its centre lies along the leg's normal at
/// `p0`, at the radius `|leg| cot a`).
fn circular_span(
    p0: Point3,
    p1: Point3,
    p2: Point3,
    w: f64,
    tol: f64,
) -> Option<(Point3, f64, Vec3)> {
    let (leg0, leg2, chord) = (p1 - p0, p1 - p2, p2 - p0);
    let (a, b, c) = (leg0.length(), leg2.length(), chord.length());
    if a <= tol || c <= tol || (a - b).abs() > tol {
        return None;
    }
    let cos = leg0.dot(chord) / (a * c);
    let normal = leg0.cross(chord);
    let n = normal.length();
    let sin = n / (a * c);
    if sin.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return None;
    }
    let radius = a * cos / sin;
    // the weight's error moves the arc's middle off the circle by about the leg times it
    if (w - cos).abs() * a > tol || !radius.is_finite() {
        return None;
    }
    let normal = normal * (1.0 / n);
    // towards the centre from p0: in the plane, square to the leg, on the chord's side
    let inward = normal.cross(leg0) * (1.0 / a);
    Some((p0 + inward * radius, radius, normal))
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

#[cfg(test)]
mod tests {
    use super::{section_is_bent_square_to_axis, section_is_straight_or_circular};
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::math::{Point3, Vec3};
    use crate::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
    use crate::nurbs::math::{CPoint, NOW};

    /// A clamped curve of `degree` over `points` (x, y, z and a weight; `None` stores the point
    /// unweighted) and `knots`.
    fn curve(degree: usize, points: &[([f64; 3], Option<f64>)], knots: &[f64]) -> BSplineCurve {
        let cpts: Vec<CPoint> = points
            .iter()
            .map(|&([x, y, z], w)| match w {
                Some(w) => CPoint::new(x * w, y * w, z * w, w),
                None => CPoint::new(x, y, z, NOW),
            })
            .collect();
        BSplineCurve::from_data(3, cpts.len() - 1, knots.len() - 1, degree, &cpts, knots).unwrap()
    }

    const CUBIC: [f64; 8] = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];

    /// A cubic flank bowed off its chord: freeform, however its weights are stored (all one,
    /// all equal, or varying), so the rule reads its wall.
    #[test]
    fn a_bowed_section_is_freeform_whatever_its_weights() {
        let at = [
            [4.0, 0.0, -1.0],
            [4.2, 0.0, -0.3],
            [4.2, 0.0, 0.3],
            [4.0, 0.0, 1.0],
        ];
        for weights in [
            [None; 4],
            [Some(1.0); 4],
            [Some(2.0); 4],
            [Some(1.0), Some(3.0), Some(3.0), Some(1.0)],
            [Some(1.0), Some(0.5), Some(2.0), Some(1.0)],
        ] {
            let points: Vec<_> = at.iter().copied().zip(weights).collect();
            assert!(
                !section_is_straight_or_circular(&curve(3, &points, &CUBIC), 1e-6).unwrap(),
                "{weights:?}"
            );
        }
    }

    /// The control points are read, not samples. A cubic whose middle control points sit 1e-3
    /// off its chord on opposite sides leaves the chord by up to about 2.9e-4 (3e-3 t (1 - t)
    /// (1 - 2t) at t = 0.21): freeform. Control points within the tolerance of the chord hold
    /// the curve there (the convex hull): straight, weighted or not.
    #[test]
    fn a_nearly_straight_cubic_is_freeform_unless_its_control_points_are_on_the_chord() {
        let wiggle = [
            ([0.0, 0.0, 0.0], None),
            ([1.0, 1e-3, 0.0], None),
            ([2.0, -1e-3, 0.0], None),
            ([3.0, 0.0, 0.0], None),
        ];
        assert!(!section_is_straight_or_circular(&curve(3, &wiggle, &CUBIC), 1e-6).unwrap());
        // the same points within tolerance of the chord: straight, stored with weights or not
        for w in [None, Some(1.0), Some(2.0)] {
            let straight = [
                ([0.0, 0.0, 0.0], w),
                ([1.0, 1e-7, 0.0], w),
                ([2.0, -1e-7, 0.0], w),
                ([3.0, 0.0, 0.0], w),
            ];
            assert!(section_is_straight_or_circular(&curve(3, &straight, &CUBIC), 1e-6).unwrap());
        }
    }

    /// A circle is told apart by its plane alone: square to the screw axis, or not (a plane
    /// through the axis, beside it, or oblique). A line never counts.
    #[test]
    fn only_a_circle_square_to_the_axis_is_held_to_the_partner() {
        let disc = BSplineCurve::create_circle_segment(
            3,
            &Axis2Placement::new(Point3::new(10.0, 0.0, 0.0), Vec3::X, Vec3::Y),
            1.0,
            0.0,
            360.0,
            NurbCircleParam::Quadratic,
        )
        .unwrap();
        assert!(section_is_straight_or_circular(&disc, 1e-6).unwrap());
        assert!(section_is_bent_square_to_axis(&disc, Vec3::Z, 1e-6).unwrap());
        assert!(section_is_bent_square_to_axis(&disc, -Vec3::Z, 1e-6).unwrap());
        for axis in [Vec3::X, Vec3::Y, Vec3::new(0.0, 1.0, 1.0)] {
            assert!(!section_is_bent_square_to_axis(&disc, axis, 1e-6).unwrap());
        }
        let line = curve(
            1,
            &[([1.0, 0.0, 0.0], None), ([2.0, 0.0, 0.0], None)],
            &[0.0, 0.0, 1.0, 1.0],
        );
        assert!(!section_is_bent_square_to_axis(&line, Vec3::Z, 1e-6).unwrap());
    }

    /// Circles and arcs as the kernel makes them pass; an ellipse's quarter, a conic but no
    /// circle, and a quadratic whose middle weight is not the circle's are freeform.
    #[test]
    fn circular_arcs_pass_and_other_conics_do_not() {
        for (start, end) in [(0.0, 360.0), (0.0, 90.0), (-30.0, 200.0), (10.0, 20.0)] {
            let arc = BSplineCurve::create_circle_segment(
                3,
                &Axis2Placement::default(),
                2.5,
                start,
                end,
                NurbCircleParam::Quadratic,
            )
            .unwrap();
            assert!(
                section_is_straight_or_circular(&arc, 1e-6).unwrap(),
                "{start}..{end}"
            );
        }
        let quadratic = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let h = core::f64::consts::FRAC_1_SQRT_2;
        // a quarter of the ellipse x²/4 + y² = 1: the circle's quarter scaled by 2 along x
        let ellipse = [
            ([2.0, 0.0, 0.0], Some(1.0)),
            ([2.0, 1.0, 0.0], Some(h)),
            ([0.0, 1.0, 0.0], Some(1.0)),
        ];
        assert!(!section_is_straight_or_circular(&curve(2, &ellipse, &quadratic), 1e-6).unwrap());
        // the unit circle's quarter with the middle weight 0.8, not cos 45°
        let off = [
            ([1.0, 0.0, 0.0], Some(1.0)),
            ([1.0, 1.0, 0.0], Some(0.8)),
            ([0.0, 1.0, 0.0], Some(1.0)),
        ];
        assert!(!section_is_straight_or_circular(&curve(2, &off, &quadratic), 1e-6).unwrap());
        let quarter = [
            ([1.0, 0.0, 0.0], Some(1.0)),
            ([1.0, 1.0, 0.0], Some(h)),
            ([0.0, 1.0, 0.0], Some(1.0)),
        ];
        assert!(section_is_straight_or_circular(&curve(2, &quarter, &quadratic), 1e-6).unwrap());
    }
}
