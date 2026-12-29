//! Facing planes: whether two planar faces look at each other across material, how far apart
//! they are, and the plane halfway between them. The geometry under a mid-surface of a thin
//! wall (the face pairing of a wall's two sides).
//!
//! A face's plane is given as a point on it and its outward unit normal, as the face's side of
//! its shell has it. Two planes face each other across material when their outward normals run
//! opposite ways and each lies behind the other: the material is between them, so the outward normals point away from
//! each other. Planes whose outward normals point toward each other bound air, not a wall, and
//! two planes at the same place bound nothing between them: neither pairs.
//!
//! The two planes count as parallel when the lean between them moves the far end of the wall by
//! no more than the kernel's zone tolerance ([`Tolerances::zone_tol_3d`]) over `reach`, how far
//! the faces' points lie from the planes' points ([`leans_within`]), never within a fixed angle:
//! half a degree is 8.7 mm on a wall 1 m tall, and a mid-sheet taken parallel to one side of
//! such a wall would stand that far off its middle at the top. The thickness is measured along
//! the first plane's normal from its point to where that line meets the second plane (so any
//! point of the second plane gives it), and the plane halfway is parallel to it: within the zone
//! tolerance of the true middle all over the reach. A pair that leans more (a drafted wall, by
//! however little) is not paired here: [`drafted_planes`] gives its exact bisector.
//!
//! Drafted planes: two planes whose outward normals point apart but lean past that over the reach
//! (a moulded or cast wall, its sides drafted). The plane halfway between them is their
//! bisector: the points as far behind one as behind the other, through the line the two planes
//! meet in. With `da` and `db` how far a point stands in front of each plane (negative behind
//! it), the bisector is `da = db`, the plane with normal `ua - ub` (the two unit outward normals),
//! and the wall's thickness at a point is the length of the bisector's normal line through it
//! between the two planes, `-(da + db) / cos(draft / 2)`: positive where the point lies behind
//! both (in the wall), zero on the line they meet in. Exact: every quantity is a closed form of
//! the two planes. Whether the material is between them where the faces overlap is the caller's
//! to read from the thickness at the overlap's points.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.
//!
//! [`Tolerances::zone_tol_3d`]: crate::kernel::Tolerances::zone_tol_3d
//! [`leans_within`]: crate::geom::tol::leans_within

use crate::error::{Result, SolidError};
use crate::geom::tol::leans_within;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;

const OP: &str = "surface::face_pair::facing_planes";

/// A planar face's plane: a point on it and the face's outward normal (any nonzero length).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutwardPlane {
    /// A point on the plane.
    pub point: Point3,
    /// The face's outward normal, as its shell has the face's side.
    pub outward: Vec3,
}

/// Two planes that face each other across material.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FacingPlanes {
    /// The distance between the planes, along the first plane's normal: the wall's thickness.
    /// Always greater than the kernel's zone tolerance.
    pub thickness: f64,
    /// A point on the plane halfway between them.
    pub mid_point: Point3,
    /// The unit normal of the first plane: the halfway plane's side toward the first plane.
    pub toward_first: Vec3,
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// How far the points of two faces lie from `a`'s plane point, the reach over which the lean
/// between their planes is judged: `reach[0]` from `a.point`, and `reach[1]` from `b.point`
/// carried to `a.point` by the distance between the two points.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a reach that is negative or not a number.
fn pair_reach(
    op: &'static str,
    a: &OutwardPlane,
    b: &OutwardPlane,
    reach: [f64; 2],
) -> Result<f64> {
    if reach.iter().any(|r| r.is_nan() || *r < 0.0) {
        return Err(SolidError::InvalidInput {
            operation: op,
            reason: "a face's reach must be a number and not negative",
        });
    }
    Ok(reach[0].max((b.point - a.point).length() + reach[1]))
}

/// Whether `a` and `b` face each other across material, and if so across how much.
///
/// `reach` is how far each face's points lie from its own plane's point (`a`'s, then `b`'s): the
/// planes count as opposite when the lean between them stays within the zone tolerance over the
/// farthest of those points from `a`'s ([`pair_reach`], [`leans_within`]).
///
/// `Ok(None)` is an answer, not a failure: the planes are not opposite within that, or bound air,
/// or are no farther apart than the zone tolerance.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a point or normal that is not finite, a normal of zero
/// length, or a reach that is negative or not a number.
pub fn facing_planes(
    kernel: &Kernel,
    a: &OutwardPlane,
    b: &OutwardPlane,
    reach: [f64; 2],
) -> Result<Option<FacingPlanes>> {
    if !(finite(a.point) && finite(b.point) && finite(a.outward) && finite(b.outward)) {
        return Err(SolidError::InvalidInput {
            operation: OP,
            reason: "a plane's point and normal must be finite",
        });
    }
    let (ua, ub) = (a.outward.unitize()?, b.outward.unitize()?);
    // Opposite normals: pointing apart, and leaning apart by less than the zone tolerance over
    // the faces' reach.
    let tol = kernel.tolerances;
    let reach = pair_reach(OP, a, b, reach)?;
    if ua.dot(ub) >= 0.0 || !leans_within(ua.cross(ub).length(), reach, tol.zone_tol_3d) {
        return Ok(None);
    }
    // How far behind `a.point`, along `ua`, the normal line through it meets `b`'s plane:
    // `(a.point - t ua - b.point) . ub = 0` gives `t = (a.point - b.point) . ub / (ua . ub)`,
    // whichever point represents `b`. Positive when `b` lies behind `a`: the material is between
    // them. `ua . ub` is below `-cos(asin(zone / reach))` here (at most -cos 90 degrees, for a
    // reach under the zone tolerance, where the line meets `b` at an angle all the same: the
    // quotient is checked below), so the division is safe.
    let thickness = a.point.distance_along(b.point, ub) / ua.dot(ub);
    if !thickness.is_finite() || thickness <= tol.zone_tol_3d {
        return Ok(None);
    }
    Ok(Some(FacingPlanes {
        thickness,
        mid_point: a.point - (ua * (thickness * 0.5)),
        toward_first: ua,
    }))
}

/// Radius of a round tangent to both sides of a wall. The diagonal of the
/// enclosing box bounds each face's reach from the supplied point on it,
/// including a sloping end where the two points lie at different heights.
/// Returns no radius for walls that do not face across material.
///
/// # Errors
/// As for [`facing_planes`], including a non-finite reach.
pub fn full_round_radius(
    kernel: &Kernel,
    walls: [&OutwardPlane; 2],
    bounds: [Point3; 2],
) -> Result<Option<f64>> {
    let [a, b] = walls;
    let [lo, hi] = bounds;
    let reach = (hi - lo).length();
    Ok(facing_planes(kernel, a, b, [reach; 2])?.map(|pair| pair.thickness * 0.5))
}

const DRAFT_OP: &str = "surface::face_pair::drafted_planes";

/// Two planes whose outward normals point apart, leaning apart past the zone tolerance over the
/// faces' reach: a drafted wall's two sides, and the plane halfway between them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DraftedPlanes {
    /// The angle between the two planes (radians), more than the lean [`facing_planes`] takes as
    /// parallel and less than a right angle.
    pub draft: f64,
    /// The same angle in degrees.
    pub draft_degrees: f64,
    /// The bisector: a point on it (the first plane's point dropped onto it) and its unit normal,
    /// toward the first plane's side.
    pub bisector: OutwardPlane,
    /// A frame in the bisector: the unit direction of the line the two planes meet in, and the
    /// unit direction at right angles to it in the bisector, so that `x` cross `y` is the
    /// bisector's normal.
    pub x: Vec3,
    /// See `x`.
    pub y: Vec3,
}

fn check_planes(op: &'static str, a: &OutwardPlane, b: &OutwardPlane) -> Result<(Vec3, Vec3)> {
    if !(finite(a.point) && finite(b.point) && finite(a.outward) && finite(b.outward)) {
        return Err(SolidError::InvalidInput {
            operation: op,
            reason: "a plane's point and normal must be finite",
        });
    }
    Ok((unit_normal(op, a.outward)?, unit_normal(op, b.outward)?))
}

/// `n`'s unit direction: as [`Vec3::unitize`] gives it for a normal of ordinary length, and
/// scaled before it is measured otherwise, so a finite normal whose squared length is past the
/// representable range (or below it) still gives its direction; one of zero length is refused.
pub(crate) fn unit_normal(op: &'static str, n: Vec3) -> Result<Vec3> {
    let squared = n.length_squared();
    if squared.is_finite() && squared >= crate::math::EFF_ZERO_SQ {
        return n.unitize();
    }
    n.length_and_unit()
        .map(|(_, u)| u)
        .ok_or(SolidError::InvalidInput {
            operation: op,
            reason: "a normal must not be of zero length",
        })
}

/// The bisector of `a` and `b` when their outward normals point apart (the angle between the
/// planes under a right angle) and lean apart past the zone tolerance over the faces' `reach`
/// (each face's from its own plane's point, as [`facing_planes`] takes it).
///
/// `Ok(None)` is an answer, not a failure: the planes are parallel within that (see
/// [`facing_planes`]), or their normals do not point apart. Whether material lies between
/// them is read with [`drafted_thickness`] at the points where the faces overlap.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a point or normal that is not finite, a normal of zero
/// length, or a reach that is negative or not a number.
pub fn drafted_planes(
    kernel: &Kernel,
    a: &OutwardPlane,
    b: &OutwardPlane,
    reach: [f64; 2],
) -> Result<Option<DraftedPlanes>> {
    let (ua, ub) = check_planes(DRAFT_OP, a, b)?;
    let reach = pair_reach(DRAFT_OP, a, b, reach)?;
    let sine = ua.cross(ub).length();
    if ua.dot(ub) >= 0.0 || leans_within(sine, reach, kernel.tolerances.zone_tol_3d) {
        return Ok(None);
    }
    bisector(a, b, ua, ub)
}

/// The bisector of `a` and `b` (unit outward normals `ua` and `ub`, pointing apart, not
/// parallel): [`drafted_planes`] past its test. `Ok(None)` for normals too near parallel for
/// the line the planes meet in to have a direction.
fn bisector(
    a: &OutwardPlane,
    b: &OutwardPlane,
    ua: Vec3,
    ub: Vec3,
) -> Result<Option<DraftedPlanes>> {
    let cross = ua.cross(ub);
    let sine = cross.length();
    let Ok(x) = cross.unitize() else {
        return Ok(None);
    };
    // `ua - ub` is at least sqrt 2 long here (the normals point apart), so both unitize.
    let m = (ua - ub).unitize()?;
    let y = m.cross(x);
    // The bisector `da = db` is `p . (ua - ub) = pa . ua - pb . ub`. Its point nearest `pa`,
    // `pa + t m`, has `t |ua - ub| = (pa - pb) . ub`: read from `pa`, so neither point's distance
    // from the origin enters (two planes far out with one point give that point).
    let along = a.point.distance_along(b.point, ub) / (ua - ub).length();
    let point = a.point + (m * along);
    if !finite(point) {
        return Err(SolidError::InvalidInput {
            operation: DRAFT_OP,
            reason: "the bisector's point is past the representable range",
        });
    }
    let draft = det::atan2(sine, -ua.dot(ub));
    Ok(Some(DraftedPlanes {
        draft,
        draft_degrees: draft * 180.0 / crate::math::PI,
        bisector: OutwardPlane { point, outward: m },
        x,
        y,
    }))
}

/// The thickness of the drafted wall between `a` and `b` at each of `points`: the length of the
/// bisector's normal line through the point between the two planes, positive where the point
/// lies behind both planes (in the wall), negative in front of both, zero on the line they meet
/// in. A sheet's corners on the bisector give the wall's thickness there.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a plane or point that is not finite, a normal of zero length,
/// more than [`crate::surface::mid_sheet::MAX_POINTS`] points, planes whose normals do not
/// point apart or have no line to meet in (exactly parallel), or a thickness past the representable range (a point far
/// from planes far from it).
pub fn drafted_thickness(
    _kernel: &Kernel,
    a: &OutwardPlane,
    b: &OutwardPlane,
    points: &[Point3],
) -> Result<Vec<f64>> {
    const OP: &str = "surface::face_pair::drafted_thickness";
    if points.len() > crate::surface::mid_sheet::MAX_POINTS {
        return Err(SolidError::InvalidInput {
            operation: OP,
            reason: "too many points",
        });
    }
    if !points.iter().all(|p| finite(*p)) {
        return Err(SolidError::InvalidInput {
            operation: OP,
            reason: "every point must be finite",
        });
    }
    let (ua, ub) = check_planes(OP, a, b)?;
    let Some(d) = (ua.dot(ub) < 0.0)
        .then(|| bisector(a, b, ua, ub))
        .transpose()?
        .flatten()
    else {
        return Err(SolidError::InvalidInput {
            operation: OP,
            reason: "the two planes are not drafted: parallel, or their normals do not point apart",
        });
    };
    // `cos(draft / 2)`: the bisector's normal against the first plane's, above cos 45 degrees.
    let half_cos = d.bisector.outward.dot(ua);
    points
        .iter()
        .map(|p| {
            let t = -(p.distance_along(a.point, ua) + p.distance_along(b.point, ub)) / half_cos;
            if t.is_finite() {
                Ok(t)
            } else {
                Err(SolidError::InvalidInput {
                    operation: OP,
                    reason: "a point's thickness is past the representable range",
                })
            }
        })
        .collect()
}

/// How the thickness of the drafted wall between `a` and `b` changes across its bisector: the
/// gradient of [`drafted_thickness`] (mm per mm). It lies in the bisector, square to the line the
/// two planes meet in, pointing away from it, and is `2 tan(draft / 2)` long: the thickness at
/// a point `p` of the bisector is the thickness at any other, `q`, plus this vector's dot with
/// `p - q`. With the mean over a sheet and the sheet's centroid, where the mean holds, it gives
/// the thickness everywhere on the sheet.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a plane that is not finite, a normal of zero length, or
/// planes whose normals do not point apart or have no line to meet in (exactly parallel).
pub fn drafted_thickness_gradient(
    _kernel: &Kernel,
    a: &OutwardPlane,
    b: &OutwardPlane,
) -> Result<Vec3> {
    const OP: &str = "surface::face_pair::drafted_thickness_gradient";
    let (ua, ub) = check_planes(OP, a, b)?;
    let Some(d) = (ua.dot(ub) < 0.0)
        .then(|| bisector(a, b, ua, ub))
        .transpose()?
        .flatten()
    else {
        return Err(SolidError::InvalidInput {
            operation: OP,
            reason: "the two planes are not drafted: parallel, or their normals do not point apart",
        });
    };
    // The thickness is -(p . ua + p . ub) / cos(draft / 2) plus a constant: its gradient is
    // -(ua + ub) / cos(draft / 2), square to the bisector's normal ua - ub.
    let half_cos = d.bisector.outward.dot(ua);
    Ok((ua + ub) * (-1.0 / half_cos))
}

/// How far apart a drafted wall's region and a neighbour's can stand where they only touch, as
/// a mid-sheet reads them (mm): its region is its faces seen along its bisector's normal, which
/// stands off a neighbour's, seen along its own, by up to half its thickness times
/// tan(draft / 2). Counted generously as `thickest` times the draft (radians) over 2, which is
/// more than that for every draft a wall pairs across.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a thickness or draft that is not finite or is negative.
pub fn drafted_contact_offset(thickest: f64, draft_degrees: f64) -> Result<f64> {
    if !(thickest.is_finite()
        && draft_degrees.is_finite()
        && thickest >= 0.0
        && draft_degrees >= 0.0)
    {
        return Err(SolidError::InvalidInput {
            operation: "surface::face_pair::drafted_contact_offset",
            reason: "the thickness and the draft must be finite and not negative",
        });
    }
    Ok(thickest * (draft_degrees * crate::math::PI / 180.0) * 0.5)
}

/// `plane` moved `by` behind itself, against its outward normal (a negative `by` moves it in
/// front): the face of a wall's material `by` in from that face.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a plane or distance that is not finite, or a normal of zero
/// length.
pub fn inset(plane: &OutwardPlane, by: f64) -> Result<OutwardPlane> {
    if !(finite(plane.point) && finite(plane.outward) && by.is_finite()) {
        return Err(SolidError::InvalidInput {
            operation: "surface::face_pair::inset",
            reason: "the plane and the distance must be finite",
        });
    }
    let n = unit_normal("surface::face_pair::inset", plane.outward)?;
    let point = plane.point - (n * by);
    if !finite(point) {
        return Err(SolidError::InvalidInput {
            operation: "surface::face_pair::inset",
            reason: "the moved plane's point is past the representable range",
        });
    }
    Ok(OutwardPlane { point, outward: n })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::KernelOptions;

    /// How far the test faces reach from their planes' points (mm).
    const REACH: [f64; 2] = [10.0, 10.0];

    fn kernel() -> Kernel {
        Kernel::new(&KernelOptions::default())
    }

    fn plane(p: [f64; 3], n: [f64; 3]) -> OutwardPlane {
        OutwardPlane {
            point: Vec3::new(p[0], p[1], p[2]),
            outward: Vec3::new(n[0], n[1], n[2]),
        }
    }

    #[test]
    fn full_round_uses_wall_spacing_even_at_a_sloping_end() {
        let a = plane([0.0, 16.0, 5.0], [-1.0, 0.0, 0.0]);
        let b = plane([6.0, 24.0, 5.0], [1.0, 0.0, 0.0]);
        let bounds = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(6.0, 24.0, 10.0)];
        let k = kernel();
        assert_eq!(full_round_radius(&k, [&a, &b], bounds).unwrap(), Some(3.0));
        let tilted = plane([6.0, 24.0, 5.0], [1.0, 0.1, 0.0]);
        assert_eq!(full_round_radius(&k, [&a, &tilted], bounds).unwrap(), None);
    }

    #[test]
    fn a_plates_two_faces_are_its_thickness_apart_with_the_mid_plane_between() {
        // A plate 2 thick: top at z = 2 facing up, bottom at z = 0 facing down. The points need
        // not be above one another.
        let top = plane([0.0, 0.0, 2.0], [0.0, 0.0, 1.0]);
        let bottom = plane([5.0, -3.0, 0.0], [0.0, 0.0, -1.0]);
        let pair = facing_planes(&kernel(), &top, &bottom, REACH)
            .unwrap()
            .unwrap();
        assert!((pair.thickness - 2.0).abs() < 1e-12, "{pair:?}");
        assert!((pair.mid_point.z - 1.0).abs() < 1e-12, "{pair:?}");
        assert!((pair.toward_first.z - 1.0).abs() < 1e-12);
        // The other way round: the same wall, the mid plane at the same place.
        let back = facing_planes(&kernel(), &bottom, &top, REACH)
            .unwrap()
            .unwrap();
        assert!((back.thickness - 2.0).abs() < 1e-12);
        assert!((back.mid_point.z - 1.0).abs() < 1e-12);
        assert!((back.toward_first.z + 1.0).abs() < 1e-12);
    }

    #[test]
    fn the_answer_does_not_depend_on_the_normals_length_or_the_frame() {
        // A wall 3 thick across the diagonal (1, 1, 0)/sqrt 2, normals not unit.
        let s = 0.5_f64.sqrt();
        let a = plane([3.0 * s, 3.0 * s, 0.0], [10.0 * s, 10.0 * s, 0.0]);
        let b = plane([0.0, 0.0, 7.0], [-s, -s, 0.0]);
        let pair = facing_planes(&kernel(), &a, &b, REACH).unwrap().unwrap();
        assert!((pair.thickness - 3.0).abs() < 1e-12, "{pair:?}");
        let mid_distance = pair.mid_point.dot(Vec3::new(s, s, 0.0));
        assert!((mid_distance - 1.5).abs() < 1e-12, "{pair:?}");
    }

    #[test]
    fn planes_that_bound_air_or_nothing_do_not_pair() {
        let k = kernel();
        // Normals pointing toward each other: a gap, not a wall.
        let low = plane([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let high = plane([0.0, 0.0, 2.0], [0.0, 0.0, -1.0]);
        assert_eq!(facing_planes(&k, &low, &high, REACH).unwrap(), None);
        // Opposite and at the same place: nothing between them.
        let same_a = plane([0.0, 0.0, 1.0], [0.0, 0.0, 1.0]);
        let same_b = plane([4.0, 4.0, 1.0], [0.0, 0.0, -1.0]);
        assert_eq!(facing_planes(&k, &same_a, &same_b, REACH).unwrap(), None);
        // Just past the zone tolerance apart pairs; at it does not.
        let zone = k.tolerances.zone_tol_3d;
        let thin = plane([0.0, 0.0, 2.0 * zone], [0.0, 0.0, 1.0]);
        let floor = plane([0.0, 0.0, 0.0], [0.0, 0.0, -1.0]);
        assert!(facing_planes(&k, &thin, &floor, REACH).unwrap().is_some());
        let at_zone = plane([0.0, 0.0, zone], [0.0, 0.0, 1.0]);
        assert_eq!(facing_planes(&k, &at_zone, &floor, REACH).unwrap(), None);
    }

    #[test]
    fn a_lean_within_the_zone_tolerance_over_the_reach_pairs_and_one_past_it_does_not() {
        // Test change: this was `a_tilt_within_the_angular_tolerance_pairs_and_one_past_it_does_not`,
        // which paired a 0.4 degree tilt at any reach. Over the faces' reach `R` a lean whose sine
        // is `s` puts the far end of the second face `R s` off the plane parallel to the first:
        // 0.4 degrees is 0.07 mm over the 12 mm here (the points 2 apart, each face reaching 10
        // from its point), and 6.98 mm on a wall 1000 tall, where the old window still called the
        // two sides parallel and took the mid-sheet parallel to one of them. A pair counts as
        // parallel only when `R s` is within the zone tolerance (1e-5); past it the pair is
        // drafted and gets its exact bisector.
        let k = kernel();
        let zone = k.tolerances.zone_tol_3d;
        let top = plane([0.0, 0.0, 2.0], [0.0, 0.0, 1.0]);
        let leaning = |sine: f64| plane([0.0, 0.0, 0.0], [sine, 0.0, -(1.0 - sine * sine).sqrt()]);
        let reach = 2.0 + 10.0;
        // 0.4 degrees over 12 mm: 0.0698 mm off, not parallel (drafted instead).
        let s = det::sin(0.4_f64.to_radians());
        assert!(reach * s > 1000.0 * zone);
        assert_eq!(facing_planes(&k, &top, &leaning(s), REACH).unwrap(), None);
        assert!(drafted_planes(&k, &top, &leaning(s), REACH)
            .unwrap()
            .is_some());
        // a lean moving the far end 0.9 of the zone tolerance pairs; 1.1 of it does not
        assert!(facing_planes(&k, &top, &leaning(0.9 * zone / reach), REACH)
            .unwrap()
            .is_some());
        assert_eq!(
            facing_planes(&k, &top, &leaning(1.1 * zone / reach), REACH).unwrap(),
            None
        );
        assert!(
            drafted_planes(&k, &top, &leaning(1.1 * zone / reach), REACH)
                .unwrap()
                .is_some()
        );
        assert_eq!(
            drafted_planes(&k, &top, &leaning(0.9 * zone / reach), REACH).unwrap(),
            None
        );
        // Along the same normals (not opposite) never pairs.
        assert_eq!(
            facing_planes(&k, &top, &plane([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]), REACH).unwrap(),
            None
        );
        // Perpendicular walls (a rim and a face) never pair.
        assert_eq!(
            facing_planes(&k, &top, &plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]), REACH).unwrap(),
            None
        );
        // A reach that is no number or negative is refused.
        assert!(facing_planes(&k, &top, &leaning(0.0), [f64::NAN, 1.0]).is_err());
        assert!(drafted_planes(&k, &top, &leaning(0.0), [1.0, -1.0]).is_err());
    }

    #[test]
    fn a_tall_wall_leaning_a_third_of_a_degree_is_drafted_and_its_middle_stays_in_its_middle() {
        // A wall 1000 tall (along x), 2 thick at its foot x = 0: one side z = 2 facing up, the
        // other through the origin leaning 0.3 degrees, `z = -x tan t` facing down, so the wall
        // is 2 + x tan t thick at x (7.236 at the top). Its middle, the points as far from both
        // sides, is the bisector `2 - z = x sin t + z cos t`: z = (2 - x sin t) / (1 + cos t),
        // 1 at the foot and -1.618 at the top. The old half-degree window called the sides
        // parallel and put the mid-sheet at z = 1 all along, 2.618 off at the top. Now the pair
        // is drafted, and its bisector is that plane.
        let k = kernel();
        let t = 0.3_f64.to_radians();
        let top = plane([0.0, 0.0, 2.0], [0.0, 0.0, 1.0]);
        let side = plane([0.0, 0.0, 0.0], [-det::sin(t), 0.0, -det::cos(t)]);
        let reach = [1000.0, 1000.0];
        assert_eq!(facing_planes(&k, &top, &side, reach).unwrap(), None);
        let d = drafted_planes(&k, &top, &side, reach).unwrap().unwrap();
        assert!((d.draft - t).abs() < 1e-12, "{d:?}");
        for x in [0.0, 500.0, 1000.0] {
            let middle = Vec3::new(x, 0.0, (2.0 - x * det::sin(t)) / (1.0 + det::cos(t)));
            assert!(
                middle
                    .distance_along(d.bisector.point, d.bisector.outward)
                    .abs()
                    < 1e-9
            );
        }
        assert!(1.0 - (2.0 - 1000.0 * det::sin(t)) / (1.0 + det::cos(t)) > 2.6);
        // the old window held it
        assert!(det::sin(t) <= det::sin(0.5_f64.to_radians()));
        // A short wall leaning by the same lateral amount within tolerance (0.9e-5 over its
        // 1 mm) still pairs, with the mid plane parallel to the first side.
        let lean = 0.9 * k.tolerances.zone_tol_3d / 3.0;
        let short = plane([0.0, 0.0, 0.0], [-lean, 0.0, -(1.0 - lean * lean).sqrt()]);
        let pair = facing_planes(&k, &top, &short, [1.0, 1.0])
            .unwrap()
            .unwrap();
        assert!((pair.thickness - 2.0).abs() < 1e-12, "{pair:?}");
    }

    #[test]
    fn a_tilted_second_plane_gives_one_thickness_whichever_point_represents_it() {
        // `a` is z = 2 facing up; `b` passes through the origin with normal (sin t, 0, -cos t).
        // The normal line through (0, 0, 2) is the z axis, which meets `b` at the origin:
        // thickness 2, mid point (0, 0, 1). The point (1000, 0, 1000 tan t) is on `b` too,
        // (1000 sin t - 1000 tan t cos t = 0), and must give the same answer.
        // Test change: t was 0.4 degrees, which the old half-degree window took as parallel;
        // over the ~1010 mm this pair reaches that leans 7 mm. t = 5e-9 rad leans 5.1e-6 over
        // it, within the zone tolerance (1e-5), so the pair is still parallel.
        let k = kernel();
        let t = 5.0e-9_f64;
        let top = plane([0.0, 0.0, 2.0], [0.0, 0.0, 1.0]);
        let n = [det::sin(t), 0.0, -det::cos(t)];
        for p in [[0.0, 0.0, 0.0], [1000.0, 0.0, 1000.0 * det::tan(t)]] {
            let pair = facing_planes(&k, &top, &plane(p, n), REACH)
                .unwrap()
                .unwrap();
            assert!((pair.thickness - 2.0).abs() < 1e-9, "{p:?}: {pair:?}");
            assert!(
                (pair.mid_point - Vec3::new(0.0, 0.0, 1.0)).length() < 1e-9,
                "{pair:?}"
            );
        }
    }

    #[test]
    fn hostile_input_is_refused_not_answered() {
        let k = kernel();
        let good = plane([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        for bad in [
            plane([f64::NAN, 0.0, 0.0], [0.0, 0.0, -1.0]),
            plane([0.0, f64::INFINITY, 0.0], [0.0, 0.0, -1.0]),
            plane([0.0, 0.0, 0.0], [0.0, f64::NAN, -1.0]),
            plane([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
        ] {
            assert!(facing_planes(&k, &good, &bad, REACH).is_err(), "{bad:?}");
            assert!(facing_planes(&k, &bad, &good, REACH).is_err(), "{bad:?}");
        }
    }

    /// A wedge: the bottom face z = 0 (facing down) and the top face through (0, 0, 2) tilted
    /// `deg` about the y axis, rising with x (`z = 2 + x tan deg`, facing up and back).
    fn wedge(deg: f64) -> (OutwardPlane, OutwardPlane) {
        let t = deg.to_radians();
        let top = plane([0.0, 0.0, 2.0], [-det::sin(t), 0.0, det::cos(t)]);
        let bottom = plane([7.0, 3.0, 0.0], [0.0, 0.0, -1.0]);
        (top, bottom)
    }

    #[test]
    fn a_wedges_bisector_halves_the_draft_through_the_line_the_faces_meet_in() {
        let k = kernel();
        let deg = 4.0_f64;
        let (top, bottom) = wedge(deg);
        let d = drafted_planes(&k, &top, &bottom, REACH).unwrap().unwrap();
        assert!((d.draft_degrees - deg).abs() < 1e-12, "{d:?}");
        assert!((d.draft - deg.to_radians()).abs() < 1e-12);
        // The bisector is tilted half the draft, its normal toward the top face.
        let half = (deg * 0.5).to_radians();
        let m = d.bisector.outward;
        assert!(
            (m - Vec3::new(-det::sin(half), 0.0, det::cos(half))).length() < 1e-12,
            "{m:?}"
        );
        // The faces meet on the line z = 0, x = -2 / tan(deg); the bisector passes through it.
        let line = Vec3::new(-2.0 / det::tan(deg.to_radians()), 0.0, 0.0);
        assert!(line.distance_along(d.bisector.point, m).abs() < 1e-9);
        // The frame: x along the line (the y axis), y in the bisector, x cross y the normal.
        assert!((d.x.cross(d.y) - m).length() < 1e-12);
        assert!(d.x.x.abs() < 1e-12 && d.x.z.abs() < 1e-12 && (d.x.y.abs() - 1.0).abs() < 1e-12);
        assert!(d.y.dot(m).abs() < 1e-12);
        // `s` along the bisector from the line, the wall is 2 s tan(draft / 2) thick.
        let along = Vec3::new(det::cos(half), 0.0, det::sin(half));
        let s = [5.0, 28.6, 100.0];
        let points: Vec<Vec3> = s.iter().map(|s| line + along * *s).collect();
        let t = drafted_thickness(&k, &top, &bottom, &points).unwrap();
        for (s, t) in s.iter().zip(&t) {
            let expected = 2.0 * s * det::tan(half);
            assert!(
                (t - expected).abs() < 1e-9,
                "at {s}: {t} against {expected}"
            );
        }
        // A point off the bisector, (0, 0, 1): the chord along the bisector's normal through it
        // is the sum of its depths behind the two planes over cos(draft / 2).
        let p = Vec3::new(0.0, 0.0, 1.0);
        let da = det::cos(deg.to_radians()) * (1.0 - 2.0);
        let db = -1.0;
        let t = drafted_thickness(&k, &top, &bottom, &[p]).unwrap();
        assert!((t[0] + (da + db) / det::cos(half)).abs() < 1e-12, "{t:?}");
        // Either face first: the same bisector, its normal toward the other face.
        let back = drafted_planes(&k, &bottom, &top, REACH).unwrap().unwrap();
        assert!((back.bisector.outward + m).length() < 1e-12);
        assert!(line.distance_along(back.bisector.point, m).abs() < 1e-9);
        let t_back = drafted_thickness(&k, &bottom, &top, &points).unwrap();
        let t_fwd = drafted_thickness(&k, &top, &bottom, &points).unwrap();
        for (x, y) in t_fwd.iter().zip(&t_back) {
            assert!((x - y).abs() < 1e-9, "{x} against {y}");
        }
    }

    #[test]
    fn past_the_line_the_faces_meet_in_and_across_air_the_thickness_is_negative() {
        let k = kernel();
        let (top, bottom) = wedge(3.0);
        let line = Vec3::new(-2.0 / det::tan(3.0_f64.to_radians()), 0.0, 0.0);
        let beyond = line - Vec3::new(10.0, 0.0, 0.0);
        let on_line = drafted_thickness(&k, &top, &bottom, &[line, beyond]).unwrap();
        assert!(on_line[0].abs() < 1e-9, "{on_line:?}");
        assert!(on_line[1] < 0.0, "{on_line:?}");
        // Normals toward each other across a gap: a bisector, but no wall anywhere near.
        let t = 3.0_f64.to_radians();
        let floor = plane([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let roof = plane([0.0, 0.0, 2.0], [det::sin(t), 0.0, -det::cos(t)]);
        assert!(drafted_planes(&k, &floor, &roof, REACH).unwrap().is_some());
        let gap = drafted_thickness(&k, &floor, &roof, &[Vec3::new(0.0, 0.0, 1.0)]).unwrap();
        assert!(gap[0] < 0.0, "{gap:?}");
    }

    #[test]
    fn parallel_or_same_way_planes_are_not_drafted() {
        let k = kernel();
        // Parallel within the zone tolerance over the reach: `facing_planes` pairs them. Test
        // change: this was a 0.4 degree wedge, parallel under the old half-degree window; over
        // the wedge's reach (its points 7.9 apart, each face 10 from its point: 17.9) 0.4 degrees
        // leans 0.125 mm, so it is drafted now. 1e-7 degrees leans 3.1e-8.
        let (top, bottom) = wedge(1.0e-7);
        assert_eq!(drafted_planes(&k, &top, &bottom, REACH).unwrap(), None);
        let (top, bottom) = wedge(0.4);
        assert!(drafted_planes(&k, &top, &bottom, REACH).unwrap().is_some());
        // Test change: the thickness was refused for the 0.4 degree wedge, parallel under the old
        // window. It answers for any pair whose planes meet in a line (the bisector is exact),
        // and is refused for planes exactly parallel, which meet in none.
        assert!(drafted_thickness(&k, &top, &bottom, &[Vec3::new(0.0, 0.0, 1.0)]).is_ok());
        let (top, bottom) = wedge(0.0);
        assert!(drafted_thickness(&k, &top, &bottom, &[Vec3::new(0.0, 0.0, 1.0)]).is_err());
        let (top, bottom) = wedge(0.6);
        assert!(drafted_planes(&k, &top, &bottom, REACH).unwrap().is_some());
        // Normals the same way, or at right angles: no wall between them.
        let up = plane([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let tilted_up = plane([0.0, 0.0, 2.0], [0.1, 0.0, 1.0]);
        assert_eq!(drafted_planes(&k, &up, &tilted_up, REACH).unwrap(), None);
        let side = plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        assert_eq!(drafted_planes(&k, &up, &side, REACH).unwrap(), None);
    }

    #[test]
    fn a_plane_moves_behind_itself_by_the_inset() {
        let p = inset(&plane([1.0, 2.0, 3.0], [0.0, 0.0, 5.0]), 0.25).unwrap();
        assert!((p.point - Vec3::new(1.0, 2.0, 2.75)).length() < 1e-12);
        assert!((p.outward - Vec3::new(0.0, 0.0, 1.0)).length() < 1e-12);
        assert!(inset(&plane([0.0; 3], [0.0; 3]), 1.0).is_err());
        // A normal whose squared length overflows still gives its direction.
        let far = inset(&plane([1.0, 2.0, 3.0], [0.0, 0.0, 1e200]), 0.25).unwrap();
        assert!(
            (far.point - Vec3::new(1.0, 2.0, 2.75)).length() < 1e-12,
            "{far:?}"
        );
        assert!(
            (far.outward - Vec3::new(0.0, 0.0, 1.0)).length() < 1e-12,
            "{far:?}"
        );
        assert!(inset(&plane([0.0; 3], [0.0, 0.0, 1.0]), f64::NAN).is_err());
    }

    #[test]
    fn planes_far_from_the_origin_keep_their_bisector_and_overflow_is_refused() {
        let k = kernel();
        // Both planes through (0, 0, 1e308), the second tilted 3 degrees: the shared point is on
        // the bisector, read relative to it, with no overflow.
        let t = 3.0_f64.to_radians();
        let far = [0.0, 0.0, 1e308];
        let a = plane(far, [0.0, 0.0, 1.0]);
        let b = plane(far, [det::sin(t), 0.0, -det::cos(t)]);
        let d = drafted_planes(&k, &a, &b, REACH).unwrap().unwrap();
        assert_eq!(d.bisector.point, Vec3::new(0.0, 0.0, 1e308), "{d:?}");
        // An inset that would carry a plane past the representable range is refused; a finite
        // one either way is not.
        let top = plane([0.0, 0.0, 1e308], [0.0, 0.0, 1.0]);
        assert!(inset(&top, -1e308).is_err());
        assert!(inset(&top, 1e300).is_ok() && inset(&top, -1e300).is_ok());
        // Both planes through (0, 0, -1e308) and a point at (0, 0, 1e308): the two distances
        // are opposite infinities, and their sum no number: refused, not answered as NaN.
        let low = [0.0, 0.0, -1e308];
        let (a, b) = (plane(low, [0.0, 0.0, 1.0]), plane(low, [0.05, 0.0, -1.0]));
        assert!(drafted_thickness(&k, &a, &b, &[Vec3::new(0.0, 0.0, 1e308)]).is_err());
    }

    #[test]
    fn a_normal_of_any_finite_length_gives_its_direction() {
        let k = kernel();
        let (top, bottom) = wedge(3.0);
        let want = drafted_planes(&k, &top, &bottom, REACH).unwrap().unwrap();
        // The wedge's normals scaled so that their squared length overflows, or underflows.
        for s in [1e200, 1e-200] {
            let big = |p: &OutwardPlane| OutwardPlane {
                point: p.point,
                outward: p.outward * s,
            };
            let d = drafted_planes(&k, &big(&top), &big(&bottom), REACH)
                .unwrap()
                .unwrap();
            assert!(
                (d.bisector.outward.length() - 1.0).abs() < 1e-12,
                "{s:e}: {d:?}"
            );
            assert!(
                (d.bisector.outward - want.bisector.outward).length() < 1e-12,
                "{s:e}: {d:?}"
            );
            assert!((d.draft - want.draft).abs() < 1e-12, "{s:e}: {d:?}");
        }
    }

    #[test]
    fn a_drafted_walls_thickness_grows_along_its_gradient() {
        // The 3 degree wedge: the gradient lies in the bisector, square to the line the faces
        // meet in (along y), 2 tan 1.5 degrees long, and moving along it changes the thickness
        // by its length per mm.
        let k = kernel();
        let (top, bottom) = wedge(3.0);
        let d = drafted_planes(&k, &top, &bottom, REACH).unwrap().unwrap();
        let g = drafted_thickness_gradient(&k, &top, &bottom).unwrap();
        let want = 2.0 * det::tan(1.5_f64.to_radians());
        assert!((g.length() - want).abs() < 1e-12, "{g:?}");
        assert!(
            g.dot(d.bisector.outward).abs() < 1e-12 && g.dot(d.x).abs() < 1e-12,
            "{g:?} {d:?}"
        );
        let p = d.bisector.point + d.y * 10.0;
        let q = p + g * (1.0 / g.length()) * 5.0;
        let t = drafted_thickness(&k, &top, &bottom, &[p, q]).unwrap();
        assert!((t[1] - t[0] - 5.0 * want).abs() < 1e-9, "{t:?}");
        // Parallel planes have no gradient to give.
        let flat = plane([0.0, 0.0, -1.0], [0.0, 0.0, -1.0]);
        let lid = plane([0.0, 0.0, 2.0], [0.0, 0.0, 1.0]);
        assert!(drafted_thickness_gradient(&k, &lid, &flat).is_err());
    }

    #[test]
    fn the_contact_offset_is_the_thickest_times_half_the_draft() {
        let at = drafted_contact_offset(4.0, 6.0).unwrap();
        assert!(
            (at - 4.0 * 6.0_f64.to_radians() * 0.5).abs() < 1e-15,
            "{at}"
        );
        assert_eq!(drafted_contact_offset(4.0, 0.0).unwrap(), 0.0);
        for (t, d) in [
            (f64::NAN, 1.0),
            (1.0, f64::INFINITY),
            (-1.0, 1.0),
            (1.0, -1.0),
        ] {
            assert!(drafted_contact_offset(t, d).is_err(), "{t} {d}");
        }
    }

    #[test]
    fn drafted_hostile_input_is_refused() {
        let k = kernel();
        let (top, bottom) = wedge(3.0);
        for bad in [
            plane([f64::NAN, 0.0, 0.0], [0.0, 0.0, -1.0]),
            plane([0.0, 0.0, 0.0], [0.0, f64::INFINITY, -1.0]),
            plane([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
        ] {
            assert!(drafted_planes(&k, &top, &bad, REACH).is_err(), "{bad:?}");
            assert!(drafted_planes(&k, &bad, &top, REACH).is_err(), "{bad:?}");
        }
        assert!(drafted_thickness(&k, &top, &bottom, &[Vec3::new(f64::NAN, 0.0, 0.0)]).is_err());
    }
}
