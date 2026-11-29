//! The half of a sphere a tool run along a travel ends on, as a sheet's section (not upstream,
//! #23669): a straight line along a travel meets a sphere twice, once going into the solid ball
//! and once coming out of it. A tool run along the travel and cut at the sphere ends where it
//! crosses the sphere the way it does at a point picked on it. The hemisphere facing that way,
//! its rim carried on as a cylinder of the sphere's radius along the travel, is a sheet such a
//! line meets once at most: the cup facing back the way the travel comes, its skirt run on ahead,
//! where the line goes in; the cup facing ahead, its skirt run back, where it comes out.
//!
//! [`sphere_crossing`] reads which crossing a point of the sphere is, [`offset_radius`] the radius
//! of the sphere a To offset past that crossing ends on, [`end_radius`] that radius as the kernel
//! can cut at it, and [`facing_cup`] the cup's section, to be revolved about the travel through
//! the centre.
//!
//! **Tolerance.** Two surfaces closer than the intersection tolerance of the bodies they belong to
//! (the sum of their zone tolerances, [`crate::geom::tol::xsect_tol_3d_from_zones`]) are one
//! surface to a boolean of those bodies. A To offset under that tolerance puts the end within it of
//! the sphere all over: the shell between the sphere and the offset sphere is thinner than the
//! boolean tells from a surface, and it merges the two (removing nothing) or leaves a result its
//! check refuses, by which side of the zone tolerance the shell falls. Such an offset is refused
//! ([`EndRefused::Thinner`]). An offset sphere whose radius is within the tolerance of a round side
//! of the tool about the same line (a circle of the profile centred on the line through the
//! sphere's centre along the travel) meets that side all along a band, not across it: it is that
//! side's radius, which ends the side tangentially on the sphere ([`end_radius`]).

use crate::curve::from_parameters::zone_tolerance;
use crate::geom::vector3d::{Point3, Vec3};
use crate::math::{HALF_PI, PI};

/// How near the rim seen along the travel a point of the sphere may lie, as a fraction of the
/// radius measured along the travel from the plane through the centre square to it, before it is
/// taken to lie on the rim. A pick there is on neither crossing, and goes to the one further
/// along the travel: coming out of the ball (as a tie between a line's meetings goes ahead).
pub const ON_RIM: f64 = 1.0e-9;

/// Whether the point `near` of the sphere about `center` of `radius` lies where a line along
/// `travel` (any length) comes out of the ball (`true`) or goes into it (`false`): ahead of the
/// plane through the centre square to the travel, or behind it. A point on the rim, within
/// [`ON_RIM`] of the radius of that plane, comes out (the crossing further along the travel), so
/// the answer runs on without a gap from one side of the rim. `None` for a travel of no length or
/// a value or radius that is not finite (or not positive).
#[must_use]
pub fn sphere_crossing(center: Point3, radius: f64, near: Point3, travel: Vec3) -> Option<bool> {
    if !(radius.is_finite() && radius > 0.0) {
        return None;
    }
    let t = travel.unitize().ok()?;
    let along = (near - center).dot(t);
    if !along.is_finite() {
        return None;
    }
    Some(along >= -ON_RIM * radius)
}

/// The radius of the sphere `offset` past the sphere of `radius` along the travel at the crossing
/// `leaving` ([`sphere_crossing`]), a negative offset that far short of it: past the crossing
/// where a line comes out of the ball lies outside it (a larger radius), past the one where it
/// goes in lies inside it (a smaller one). `None` where that sphere has no size (the offset
/// reaches the centre or beyond) or a value is not finite.
#[must_use]
pub fn offset_radius(radius: f64, offset: f64, leaving: bool) -> Option<f64> {
    let r = if leaving {
        radius + offset
    } else {
        radius - offset
    };
    (r.is_finite() && r > 0.0 && radius.is_finite()).then_some(r)
}

/// The intersection tolerance of two bodies whose records state the (intersection) tolerances `a`
/// and `b`: the sum of their zone tolerances, half of each
/// ([`crate::curve::from_parameters::zone_tolerance`]); `2e-5` for two bodies at the kernel's
/// default. The tolerance [`end_radius`] and [`coaxial_round`] work at.
#[must_use]
pub fn pair_tolerance(a: f64, b: f64) -> f64 {
    zone_tolerance(a) + zone_tolerance(b)
}

/// Why a To offset from a sphere has no end the kernel can cut at ([`end_radius`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EndRefused {
    /// The offset reaches the centre of the sphere or beyond it: the sphere it ends on has no size.
    NoSize,
    /// The offset is shorter than the bodies' intersection tolerance: the end lies within it of
    /// the sphere, a shell thinner than a boolean tells from the face.
    Thinner,
    /// A value is not finite, or the radius or tolerance is not positive.
    Unusable,
}

/// The radius of the sphere a tool ends on `offset` past the sphere of `radius` at the crossing
/// `leaving` ([`offset_radius`]), as the kernel can cut at it at the intersection tolerance
/// `tolerance` of the tool and the body the sphere bounds (the module's **Tolerance**): refused for
/// an offset shorter than the tolerance ([`EndRefused::Thinner`]) or one that leaves no sphere
/// ([`EndRefused::NoSize`]). `rounds` are the radii of the tool's round sides about the line through
/// the sphere's centre along the travel ([`coaxial_round`]): the radius within the tolerance of
/// one of them is that one's (the nearest), so the rule is the same on either side of it.
///
/// # Errors
/// [`EndRefused`], as above.
pub fn end_radius(
    radius: f64,
    offset: f64,
    leaving: bool,
    tolerance: f64,
    rounds: &[f64],
) -> Result<f64, EndRefused> {
    if !(radius.is_finite() && radius > 0.0 && tolerance.is_finite() && tolerance > 0.0) {
        return Err(EndRefused::Unusable);
    }
    if !offset.is_finite() {
        return Err(EndRefused::Unusable);
    }
    if offset.abs() < tolerance {
        return Err(EndRefused::Thinner);
    }
    let r = offset_radius(radius, offset, leaving).ok_or(EndRefused::NoSize)?;
    let side = rounds
        .iter()
        .copied()
        .filter(|rho| rho.is_finite() && (rho - r).abs() < tolerance)
        .min_by(|a, b| (a - r).abs().total_cmp(&(b - r).abs()));
    Ok(side.unwrap_or(r))
}

/// The radius of the round side on the cylinder of `radius` about the line through `origin` along
/// `axis` when that line is the one through `center` along `travel` within `tolerance` over
/// `reach` (the length of the tool along it): its axis within the tolerance of the centre and
/// turned from the travel by less than the tolerance over the reach. `None` otherwise, or for a
/// value that is not finite or a direction of no length.
#[must_use]
pub fn coaxial_round(
    center: Point3,
    travel: Vec3,
    origin: Point3,
    axis: Vec3,
    radius: f64,
    reach: f64,
    tolerance: f64,
) -> Option<f64> {
    if !(radius.is_finite() && radius > 0.0 && reach.is_finite() && tolerance.is_finite()) {
        return None;
    }
    let (t, a) = (travel.unitize().ok()?, axis.unitize().ok()?);
    let off = (center - origin).cross(a).length();
    let turn = t.cross(a).length() * reach;
    (off.is_finite() && off <= tolerance && turn <= tolerance).then_some(radius)
}

/// A cup's section, in the plane through `origin` spanned by `x` (the travel, unit) and `y`
/// (square to it, unit), revolved a full turn about the line through `origin` along `x`: the arc
/// about the origin of `radius` from angle `start` sweeping `sweep` (from the pole the tool ends
/// at to the rim at `(0, radius)`), then the line from `(0, radius)` to `(skirt, radius)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cup {
    /// The sphere's centre, the frame's origin.
    pub origin: Point3,
    /// The travel (unit), the axis the section is revolved about.
    pub x: Vec3,
    /// Square to `x` (unit), toward the section.
    pub y: Vec3,
    /// The sphere's radius.
    pub radius: f64,
    /// The arc's start angle in the frame: `0` (the pole ahead) or `PI` (the pole behind).
    pub start: f64,
    /// The arc's sweep from `start` to the rim: `HALF_PI` or `-HALF_PI`.
    pub sweep: f64,
    /// Where the skirt ends along `x`: on ahead (going in) or back (coming out), far enough to
    /// pass the box the cup was made for.
    pub skirt: f64,
}

/// The cup ending a tool on the sphere about `center` of `radius` run along `travel` (any
/// length) at the crossing `leaving` ([`sphere_crossing`]), its skirt reaching past the box
/// `box_min`..`box_max` (a tool's). The frame's `y` is the axis of `x`'s least size crossed out
/// of the travel, so a cup about a travel along a coordinate axis has its seam on a coordinate
/// plane. `None` for a travel of no length or a value or radius that is not finite (or not
/// positive).
#[must_use]
pub fn facing_cup(
    center: Point3,
    radius: f64,
    travel: Vec3,
    leaving: bool,
    box_min: Point3,
    box_max: Point3,
) -> Option<Cup> {
    if !(radius.is_finite() && radius > 0.0) {
        return None;
    }
    let x = travel.unitize().ok()?;
    let helper = if x.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let y = (helper - x * helper.dot(x)).unitize().ok()?;
    let reach = [box_min, box_max]
        .iter()
        .map(|q| (*q - center).length())
        .fold(0.0_f64, f64::max)
        * 2.0
        + 2.0 * radius
        + 1.0;
    if !reach.is_finite() {
        return None;
    }
    let (start, sweep, skirt) = if leaving {
        (0.0, HALF_PI, -reach)
    } else {
        (PI, -HALF_PI, reach)
    };
    Some(Cup {
        origin: center,
        x,
        y,
        radius,
        start,
        sweep,
        skirt,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: Point3 = Vec3::new(1.0, 2.0, 3.0);

    #[test]
    fn the_crossing_is_the_side_of_the_centre_the_point_lies_on() {
        let t = Vec3::new(-2.0, 0.0, 0.0);
        // Ahead of the centre along the travel (-x): the line comes out there.
        assert_eq!(sphere_crossing(C, 2.5, C - Vec3::X * 2.5, t), Some(true));
        assert_eq!(sphere_crossing(C, 2.5, C + Vec3::X * 2.5, t), Some(false));
        // On the rim, and a hair either side of it at the radius's scale.
        let rim = C + Vec3::Y * 2.5;
        assert_eq!(sphere_crossing(C, 2.5, rim, t), Some(true));
        assert_eq!(
            sphere_crossing(C, 2.5, rim - Vec3::X * 1e-12, t),
            Some(true)
        );
        assert_eq!(
            sphere_crossing(C, 2.5, rim + Vec3::X * 1e-7, t),
            Some(false)
        );
        // The rim band scales with the sphere.
        let big = C + Vec3::Y * 2.5e6;
        assert_eq!(
            sphere_crossing(C, 2.5e6, big + Vec3::X * 1e-6, t),
            Some(true)
        );
        assert_eq!(sphere_crossing(C, 0.0, rim, t), None);
        assert_eq!(sphere_crossing(C, 2.5, rim, Vec3::ZERO), None);
        assert_eq!(
            sphere_crossing(C, 2.5, Vec3::new(f64::NAN, 0.0, 0.0), t),
            None
        );
    }

    #[test]
    fn an_offset_past_the_crossing_grows_or_shrinks_the_sphere() {
        assert_eq!(offset_radius(2.5, 0.5, true), Some(3.0));
        assert_eq!(offset_radius(2.5, 0.5, false), Some(2.0));
        assert_eq!(offset_radius(2.5, -0.5, true), Some(2.0));
        assert_eq!(offset_radius(2.5, -0.5, false), Some(3.0));
        assert_eq!(offset_radius(2.5, 2.5, false), None);
        assert_eq!(offset_radius(2.5, -3.0, true), None);
        assert_eq!(offset_radius(2.5, f64::INFINITY, true), None);
    }

    #[test]
    fn an_end_within_the_tolerance_is_refused_or_is_the_round_side() {
        let tol = pair_tolerance(2e-5, 2e-5);
        assert_eq!(tol, 2e-5);
        // A shell thinner than the tolerance, either way and on either crossing, is refused; one
        // of the tolerance cuts.
        for offset in [1e-5, -1e-5, 1.9e-5, -1.9e-5, 1e-9] {
            for leaving in [true, false] {
                assert_eq!(
                    end_radius(2.5, offset, leaving, tol, &[]),
                    Err(EndRefused::Thinner)
                );
            }
        }
        assert_eq!(end_radius(2.5, 2e-5, false, tol, &[]), Ok(2.5 - 2e-5));
        assert_eq!(end_radius(2.5, -2e-5, true, tol, &[]), Ok(2.5 - 2e-5));
        assert_eq!(
            end_radius(2.5, 2.5, false, tol, &[]),
            Err(EndRefused::NoSize)
        );
        // Within the tolerance of a round side, on either side of it, the side's radius.
        for r in [1.25 - 1.9e-5, 1.25 - 1e-9, 1.25, 1.25 + 1e-9, 1.25 + 1.9e-5] {
            assert_eq!(end_radius(2.5, 2.5 - r, false, tol, &[0.5, 1.25]), Ok(1.25));
        }
        for r in [1.25 - 2.1e-5, 1.25 + 2.1e-5] {
            assert_eq!(
                end_radius(2.5, 2.5 - r, false, tol, &[1.25]),
                Ok(2.5 - (2.5 - r))
            );
        }
        assert_eq!(
            end_radius(2.5, f64::NAN, false, tol, &[]),
            Err(EndRefused::Unusable)
        );
        assert_eq!(
            end_radius(2.5, 0.5, false, 0.0, &[]),
            Err(EndRefused::Unusable)
        );
    }

    #[test]
    fn a_round_side_about_the_travel_through_the_centre_is_coaxial() {
        let (t, tol) = (Vec3::new(-2.0, 0.0, 0.0), 2e-5);
        let on = C + Vec3::X * 7.0;
        assert_eq!(coaxial_round(C, t, on, Vec3::X, 1.25, 5.0, tol), Some(1.25));
        assert_eq!(
            coaxial_round(C, t, on + Vec3::Y * 1e-5, -Vec3::X, 1.25, 5.0, tol),
            Some(1.25)
        );
        assert_eq!(
            coaxial_round(C, t, on + Vec3::Y * 0.3, Vec3::X, 1.25, 5.0, tol),
            None
        );
        let tilted = Vec3::new(1.0, 1e-5, 0.0);
        assert_eq!(coaxial_round(C, t, C, tilted, 1.25, 5.0, tol), None);
        assert_eq!(coaxial_round(C, t, C, tilted, 1.25, 1.0, tol), Some(1.25));
        assert_eq!(
            coaxial_round(C, Vec3::ZERO, C, Vec3::X, 1.25, 1.0, tol),
            None
        );
    }

    #[test]
    fn the_cup_faces_the_crossing_and_its_skirt_passes_the_box() {
        let (lo, hi) = (Vec3::new(-1.0, -1.0, -1.0), Vec3::new(4.0, 1.0, 1.0));
        let out = facing_cup(C, 2.5, Vec3::new(-3.0, 0.0, 0.0), true, lo, hi).unwrap();
        assert_eq!(out.x, -Vec3::X);
        assert!(out.y.dot(out.x).abs() < 1e-15 && (out.y.length() - 1.0).abs() < 1e-15);
        assert_eq!((out.start, out.sweep), (0.0, HALF_PI));
        let far = (lo - C).length().max((hi - C).length());
        assert!((out.skirt + (2.0 * far + 6.0)).abs() < 1e-12);
        let into = facing_cup(C, 2.5, Vec3::Z, false, lo, hi).unwrap();
        assert_eq!((into.start, into.sweep), (PI, -HALF_PI));
        assert!(into.skirt > 0.0);
        assert!(facing_cup(C, -1.0, Vec3::Z, false, lo, hi).is_none());
        assert!(facing_cup(C, 1.0, Vec3::ZERO, false, lo, hi).is_none());
        assert!(facing_cup(
            C,
            1.0,
            Vec3::Z,
            false,
            lo,
            Vec3::new(f64::INFINITY, 0.0, 0.0)
        )
        .is_none());
    }
}
