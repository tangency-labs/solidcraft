//! The half of a sphere a tool run along a travel ends on, as a sheet's section (not upstream,
//! #23669): a straight line along a travel meets a sphere twice, once going into the solid ball
//! and once coming out of it. A tool run along the travel and cut at the sphere ends where it
//! crosses the sphere the way it does at a point picked on it. The hemisphere facing that way,
//! its rim carried on as a cylinder of the sphere's radius along the travel, is a sheet such a
//! line meets once at most: the cup facing back the way the travel comes, its skirt run on ahead,
//! where the line goes in; the cup facing ahead, its skirt run back, where it comes out.
//!
//! [`sphere_crossing`] reads which crossing a point of the sphere is, [`offset_radius`] the radius
//! of the sphere a To offset past that crossing ends on, [`end_sphere`] that sphere as the tool
//! ends on it, [`cup_point`] where a line along the travel meets it, [`facing_cup`] the cup's
//! section, to be revolved about the travel through the centre, and [`fit_sphere`] the sphere
//! nearest points of a face that may be one.
//!
//! **Tolerance.** Two surfaces closer than the intersection tolerance of the bodies they belong to
//! (the sum of their zone tolerances, [`pair_tolerance`]) may be one surface to a boolean of those
//! bodies, or not: whether a boolean tells a shell that thin from the face depends on the side and
//! the thickness, not on one number. No offset is refused for its size here; the caller builds the
//! end and checks what it built (the end measured on the result). An offset sphere whose radius is
//! within the tolerance of a round side of the tool about the same line (a circle of the profile
//! whose axis is within the tolerance of the line through the sphere's centre along the travel)
//! meets that side all along a band, not across it: it is the sphere about that side's own axis of
//! that side's radius, which ends the side tangentially on its rim ([`end_sphere`]).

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
/// default. The tolerance [`end_sphere`] and [`coaxial_round`] work at.
#[must_use]
pub fn pair_tolerance(a: f64, b: f64) -> f64 {
    zone_tolerance(a) + zone_tolerance(b)
}

/// Why a To offset from a sphere has no end ([`end_sphere`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EndRefused {
    /// The offset reaches the centre of the sphere or beyond it: the sphere it ends on has no size.
    NoSize,
    /// A value is not finite, or the radius or tolerance is not positive.
    Unusable,
}

/// A round side of a tool about the line through a sphere's centre along the travel
/// ([`coaxial_round`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Round {
    /// The side's radius.
    pub radius: f64,
    /// From the sphere's centre to the side's axis, square to the travel: no longer than the
    /// tolerance the side was found coaxial at.
    pub shift: Vec3,
}

/// The sphere a tool ends on ([`end_sphere`]): about the sphere's centre moved by `shift`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct End {
    /// Its radius.
    pub radius: f64,
    /// From the sphere's centre to its centre: zero, or a round side's [`Round::shift`].
    pub shift: Vec3,
}

/// The sphere a tool ends on `offset` past the sphere of `radius` at the crossing `leaving`
/// ([`offset_radius`]), at the intersection tolerance `tolerance` of the tool and the body the
/// sphere bounds (the module's **Tolerance**): that sphere, or refused for an offset that leaves
/// no sphere ([`EndRefused::NoSize`]). `rounds` are the tool's round sides about the line through
/// the sphere's centre along the travel ([`coaxial_round`]): an offset sphere whose radius is
/// within the tolerance of one of them (the nearest) meets that side all along a band, and is
/// that side's sphere instead, of its radius about its own axis (moved by its [`Round::shift`],
/// less than the tolerance), so the side ends on its rim tangentially however the radius falls
/// about it and wherever within the tolerance its axis lies. Otherwise the end is the offset
/// sphere itself, about the centre. No offset is refused for being short: a shell thinner than
/// the tolerance is built and checked by the caller.
///
/// # Errors
/// [`EndRefused`], as above.
pub fn end_sphere(
    radius: f64,
    offset: f64,
    leaving: bool,
    tolerance: f64,
    rounds: &[Round],
) -> Result<End, EndRefused> {
    if !(radius.is_finite() && radius > 0.0 && tolerance.is_finite() && tolerance > 0.0) {
        return Err(EndRefused::Unusable);
    }
    if !offset.is_finite() {
        return Err(EndRefused::Unusable);
    }
    let r = offset_radius(radius, offset, leaving).ok_or(EndRefused::NoSize)?;
    let side = rounds
        .iter()
        .copied()
        .filter(|s| s.radius.is_finite() && (s.radius - r).abs() < tolerance)
        .min_by(|a, b| (a.radius - r).abs().total_cmp(&(b.radius - r).abs()));
    Ok(side.map_or(
        End {
            radius: r,
            shift: Vec3::ZERO,
        },
        |s| End {
            radius: s.radius,
            shift: s.shift,
        },
    ))
}

/// The round side on the cylinder of `radius` about the line through `origin` along `axis` when
/// that line is the one through `center` along `travel` within `tolerance` over `reach` (the
/// length of the tool along it): its axis within the tolerance of the centre and turned from the
/// travel by less than the tolerance over the reach. Its [`Round::shift`] is from the centre to
/// the foot of the axis there, square to the travel. `None` otherwise, or for a value that is not
/// finite or a direction of no length.
#[must_use]
pub fn coaxial_round(
    center: Point3,
    travel: Vec3,
    origin: Point3,
    axis: Vec3,
    radius: f64,
    reach: f64,
    tolerance: f64,
) -> Option<Round> {
    if !(radius.is_finite() && radius > 0.0 && reach.is_finite() && tolerance.is_finite()) {
        return None;
    }
    let (t, a) = (travel.unitize().ok()?, axis.unitize().ok()?);
    let foot = origin + a * (center - origin).dot(a);
    let across = foot - center;
    let shift = across - t * across.dot(t);
    let off = shift.length();
    let turn = t.cross(a).length() * reach;
    (off.is_finite() && off <= tolerance && turn <= tolerance).then_some(Round { radius, shift })
}

/// Where the line through `through` along `travel` meets the sphere about `center` of `radius` at
/// the crossing `leaving` ([`sphere_crossing`]): coming out of the ball (the meeting further along
/// the travel) or going into it. `None` where the line misses the sphere (or only touches it), for
/// a travel of no length or a value that is not finite.
#[must_use]
pub fn cup_point(
    center: Point3,
    radius: f64,
    through: Point3,
    travel: Vec3,
    leaving: bool,
) -> Option<Point3> {
    if !(radius.is_finite() && radius > 0.0) {
        return None;
    }
    let t = travel.unitize().ok()?;
    let w = through - center;
    let b = w.dot(t);
    let disc = b * b - (w.length_squared() - radius * radius);
    if !(disc.is_finite() && disc > 0.0) {
        return None;
    }
    let root = disc.sqrt();
    let s = if leaving { -b + root } else { -b - root };
    let q = through + t * s;
    (q.x.is_finite() && q.y.is_finite() && q.z.is_finite()).then_some(q)
}

/// Points the lines along `travel` that cross a tool's end go through: `center` (on the end's
/// axis) and an `n - 1` by `n - 1` grid over the box `box_min`..`box_max` seen along the travel,
/// in the plane through `center` square to it, inside its edges. `None` for a travel of no length
/// or a value that is not finite.
#[must_use]
pub fn end_lines(
    center: Point3,
    travel: Vec3,
    box_min: Point3,
    box_max: Point3,
    n: u32,
) -> Option<Vec<Point3>> {
    let t = travel.unitize().ok()?;
    let helper = if t.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let u = (helper - t * helper.dot(t)).unitize().ok()?;
    let v = t.cross(u);
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for i in 0..8u8 {
        let pick = |bit: u8, a: f64, b: f64| if i & bit == 0 { a } else { b };
        let c = Vec3::new(
            pick(1, box_min.x, box_max.x),
            pick(2, box_min.y, box_max.y),
            pick(4, box_min.z, box_max.z),
        );
        let w = c - center;
        for ((l, h), d) in lo.iter_mut().zip(hi.iter_mut()).zip([w.dot(u), w.dot(v)]) {
            *l = l.min(d);
            *h = h.max(d);
        }
    }
    let [lu, lv] = lo;
    let [hu, hv] = hi;
    if !(lu.is_finite() && lv.is_finite() && hu.is_finite() && hv.is_finite()) {
        return None;
    }
    let mut out = vec![center];
    let n = n.max(1);
    for i in 1..n {
        for j in 1..n {
            let (a, b) = (f64::from(i) / f64::from(n), f64::from(j) / f64::from(n));
            out.push(center + u * (lu + (hu - lu) * a) + v * (lv + (hv - lv) * b));
        }
    }
    Some(out)
}

/// The foot on the plane through `start` square to `travel` of the point `center`. `None` for a
/// travel of no length or a value that is not finite.
#[must_use]
pub fn foot_on_start(center: Point3, travel: Vec3, start: Point3) -> Option<Point3> {
    let t = travel.unitize().ok()?;
    let q = center + t * (start - center).dot(t);
    (q.x.is_finite() && q.y.is_finite() && q.z.is_finite()).then_some(q)
}

/// Whether a face whose outward normal at its point `at` is `normal` holds its material inside
/// the sphere about `center` it lies on (a ball) rather than outside it (a cavity).
#[must_use]
pub fn material_inside(center: Point3, at: Point3, normal: Vec3) -> bool {
    normal.dot(at - center) > 0.0
}

/// The sphere nearest points of a surface ([`fit_sphere`]) and how far they stray from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SphereFit {
    /// Its centre.
    pub center: Point3,
    /// Its radius: halfway between the nearest point's distance from the centre and the
    /// farthest's.
    pub radius: f64,
    /// The most any point strays from it: half the difference of those distances.
    pub deviation: f64,
}

/// The sphere through `points` (at least four, not all on a plane) in the least-squares sense of
/// `|p - c|² = r²` (linear in the centre and `r² - |c|²`, solved about the points' centroid), its
/// radius set halfway between the nearest and farthest point from that centre so the most any
/// point strays from it is least for it. `None` for fewer than four points, points on a plane or
/// a line, or a value that is not finite.
#[must_use]
pub fn fit_sphere(points: &[Point3]) -> Option<SphereFit> {
    if points.len() < 4 {
        return None;
    }
    let n = points.len() as f64;
    let mid = points.iter().fold(Vec3::ZERO, |acc, p| acc + *p) * (1.0 / n);
    // Normal equations of [2x 2y 2z 1] [c; k] = |x|² about the centroid.
    let mut m = [[0.0f64; 5]; 4];
    for p in points {
        let q = *p - mid;
        let row = [2.0 * q.x, 2.0 * q.y, 2.0 * q.z, 1.0];
        let rhs = [q.length_squared()];
        for (mi, ri) in m.iter_mut().zip(row) {
            for (mij, rj) in mi.iter_mut().zip(row.iter().chain(&rhs)) {
                *mij += ri * rj;
            }
        }
    }
    let x = solve4(m)?;
    let center = mid + Vec3::new(x[0], x[1], x[2]);
    let (lo, hi) = points.iter().fold((f64::INFINITY, 0.0f64), |(lo, hi), p| {
        let d = (*p - center).length();
        (lo.min(d), hi.max(d))
    });
    let radius = 0.5 * (lo + hi);
    let deviation = 0.5 * (hi - lo);
    (center.x.is_finite()
        && center.y.is_finite()
        && center.z.is_finite()
        && radius.is_finite()
        && radius > 0.0
        && deviation.is_finite())
    .then_some(SphereFit {
        center,
        radius,
        deviation,
    })
}

/// The solution of the 4x4 system in `m`'s first four columns with right side its fifth, by
/// elimination with partial pivoting. `None` where it is singular (a pivot not above 1e-12 of the
/// largest entry) or a value is not finite.
fn solve4(mut m: [[f64; 5]; 4]) -> Option<[f64; 4]> {
    let scale = m
        .iter()
        .flat_map(|r| r.iter().take(4))
        .fold(0.0f64, |a, v| a.max(v.abs()));
    if !(scale.is_finite() && scale > 0.0) {
        return None;
    }
    for col in 0..4 {
        // Gauss-Jordan: the row from `col` on largest in that column is the pivot.
        let pivot = m
            .iter()
            .enumerate()
            .skip(col)
            .max_by(|a, b| {
                let at = |r: &[f64; 5]| r.get(col).map_or(0.0, |v| v.abs());
                at(a.1).total_cmp(&at(b.1))
            })
            .map(|(i, _)| i)?;
        m.swap(col, pivot);
        let p = *m.get(col)?;
        let d = *p.get(col)?;
        if d.abs() <= 1e-12 * scale {
            return None;
        }
        for (i, row) in m.iter_mut().enumerate() {
            if i != col {
                let f = *row.get(col)? / d;
                for (v, pv) in row.iter_mut().zip(p) {
                    *v -= f * pv;
                }
            }
        }
    }
    let mut x = [0.0f64; 4];
    for (k, (xk, row)) in x.iter_mut().zip(&m).enumerate() {
        *xk = *row.get(4)? / *row.get(k)?;
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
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
    fn an_end_is_the_offset_sphere_or_the_round_side_it_is_within_the_tolerance_of() {
        let tol = pair_tolerance(2e-5, 2e-5);
        assert_eq!(tol, 2e-5);
        let at = |r: f64| End {
            radius: r,
            shift: Vec3::ZERO,
        };
        // No offset is refused for being short: a shell thinner than the tolerance is the offset
        // sphere, either way and on either crossing, as a thicker one is.
        for offset in [1e-9, 1e-7, 1e-5, 1.9e-5, 2e-5, 0.5] {
            assert_eq!(
                end_sphere(2.5, offset, false, tol, &[]),
                Ok(at(2.5 - offset))
            );
            assert_eq!(
                end_sphere(2.5, -offset, true, tol, &[]),
                Ok(at(2.5 - offset))
            );
            assert_eq!(
                end_sphere(2.5, offset, true, tol, &[]),
                Ok(at(2.5 + offset))
            );
        }
        assert_eq!(
            end_sphere(2.5, 2.5, false, tol, &[]),
            Err(EndRefused::NoSize)
        );
        // Within the tolerance of a round side, on either side of it, the side's sphere: its
        // radius about its own axis.
        let shift = Vec3::new(0.0, 1e-5, 0.0);
        let rounds = [
            Round {
                radius: 0.5,
                shift: Vec3::ZERO,
            },
            Round {
                radius: 1.25,
                shift,
            },
        ];
        for r in [1.25 - 1.9e-5, 1.25 - 1e-9, 1.25, 1.25 + 1e-9, 1.25 + 1.9e-5] {
            assert_eq!(
                end_sphere(2.5, 2.5 - r, false, tol, &rounds),
                Ok(End {
                    radius: 1.25,
                    shift
                })
            );
        }
        // Past the tolerance: the offset sphere, about the centre.
        for r in [1.25 - 2.1e-5, 1.25 + 2.1e-5] {
            assert_eq!(
                end_sphere(2.5, 2.5 - r, false, tol, &rounds),
                Ok(at(2.5 - (2.5 - r)))
            );
        }
        assert_eq!(
            end_sphere(2.5, 2.0, false, tol, &rounds),
            Ok(End {
                radius: 0.5,
                shift: Vec3::ZERO
            })
        );
        assert_eq!(
            end_sphere(2.5, f64::NAN, false, tol, &[]),
            Err(EndRefused::Unusable)
        );
        assert_eq!(
            end_sphere(2.5, 0.5, false, 0.0, &[]),
            Err(EndRefused::Unusable)
        );
    }

    #[test]
    fn a_round_side_about_the_travel_through_the_centre_is_coaxial() {
        let (t, tol) = (Vec3::new(-2.0, 0.0, 0.0), 2e-5);
        let on = C + Vec3::X * 7.0;
        let round = |shift: Vec3| {
            Some(Round {
                radius: 1.25,
                shift,
            })
        };
        assert_eq!(
            coaxial_round(C, t, on, Vec3::X, 1.25, 5.0, tol),
            round(Vec3::ZERO)
        );
        // An axis off the centre: the shift reaches from the centre to it, square to the travel.
        let off = Vec3::new(0.0, 1e-5, -1e-6);
        let found = coaxial_round(C, t, on + off, -Vec3::X, 1.25, 5.0, tol);
        assert!(
            found.is_some_and(|r| r.radius == 1.25 && (r.shift - off).length() < 1e-15),
            "{found:?}"
        );
        assert_eq!(
            coaxial_round(C, t, on + Vec3::Y * 0.3, Vec3::X, 1.25, 5.0, tol),
            None
        );
        let tilted = Vec3::new(1.0, 1e-5, 0.0);
        assert_eq!(coaxial_round(C, t, C, tilted, 1.25, 5.0, tol), None);
        assert_eq!(
            coaxial_round(C, t, C, tilted, 1.25, 1.0, tol),
            round(Vec3::ZERO)
        );
        assert_eq!(
            coaxial_round(C, Vec3::ZERO, C, Vec3::X, 1.25, 1.0, tol),
            None
        );
    }

    #[test]
    fn a_line_along_the_travel_meets_the_cup_on_its_crossing() {
        let t = Vec3::new(-2.0, 0.0, 0.0);
        // Through (5, 1.5, 0) about C: the sphere of radius 2.5 is met at x = ±2 from C's x.
        let through = C + Vec3::new(5.0, 1.5, 0.0);
        let out = cup_point(C, 2.5, through, t, true);
        let into = cup_point(C, 2.5, through, t, false);
        assert!(
            out.is_some_and(|q| (q - (C + Vec3::new(-2.0, 1.5, 0.0))).length() < 1e-14),
            "{out:?}"
        );
        assert!(
            into.is_some_and(|q| (q - (C + Vec3::new(2.0, 1.5, 0.0))).length() < 1e-14),
            "{into:?}"
        );
        assert_eq!(cup_point(C, 2.5, C + Vec3::Y * 3.0, t, true), None);
        assert_eq!(cup_point(C, 2.5, C + Vec3::Y * 2.5, t, true), None);
        assert_eq!(cup_point(C, 2.5, through, Vec3::ZERO, true), None);
        assert_eq!(cup_point(C, -1.0, through, t, true), None);
    }

    #[test]
    fn the_lines_through_an_end_cross_the_box_and_the_foot_lies_on_the_start() {
        let t = Vec3::new(-1.0, 0.0, 0.0);
        // A box 2 square about C seen along x.
        let (lo, hi) = (
            C + Vec3::new(-2.0, -1.0, -1.0),
            C + Vec3::new(2.5, 1.0, 1.0),
        );
        let lines = end_lines(C, t, lo, hi, 4).unwrap_or_default();
        // The axis, then a 3 by 3 grid at -0.5, 0 and 0.5 each way across it, on x = C.x.
        assert_eq!(lines.len(), 10);
        assert_eq!(lines.first().copied(), Some(C));
        for k in [-0.5f64, 0.0, 0.5] {
            for l in [-0.5f64, 0.0, 0.5] {
                let p = C + Vec3::new(0.0, k, l);
                assert!(
                    lines.iter().skip(1).any(|q| (*q - p).length() < 1e-15),
                    "{p:?} in {lines:?}"
                );
            }
        }
        assert_eq!(end_lines(C, Vec3::ZERO, lo, hi, 4), None);
        let start = Vec3::new(2.5, 0.7, -0.3);
        assert_eq!(foot_on_start(C, t, start), Some(Vec3::new(2.5, C.y, C.z)));
        assert_eq!(foot_on_start(C, Vec3::ZERO, start), None);
        // A ball's face points out from the centre; a cavity's in towards it.
        let at = C + Vec3::Y * 2.5;
        assert!(material_inside(C, at, Vec3::Y));
        assert!(!material_inside(C, at, -Vec3::Y));
    }

    #[test]
    fn points_of_a_sphere_fit_it_and_points_off_one_stray_from_it() {
        // Points on the sphere about C of radius 2.5, by latitude and longitude.
        use crate::math::det::{cos, sin};
        let on =
            |r: f64, a: f64, b: f64| C + Vec3::new(cos(a) * cos(b), sin(a) * cos(b), sin(b)) * r;
        let mut pts = Vec::new();
        for i in 0..12 {
            for j in 0..7 {
                pts.push(on(2.5, f64::from(i) * 0.5, -1.4 + f64::from(j) * 0.45));
            }
        }
        let fit = fit_sphere(&pts);
        assert!(
            fit.is_some_and(|f| (f.center - C).length() < 1e-12
                && (f.radius - 2.5).abs() < 1e-12
                && f.deviation < 1e-12),
            "{fit:?}"
        );
        // One point pushed 3e-5 out: the sphere halves the stray between it and the rest.
        pts[5] = on(2.5 + 3e-5, 2.5, -1.4 + 5.0 * 0.45);
        let fit = fit_sphere(&pts);
        assert!(
            fit.is_some_and(|f| (f.deviation - 1.5e-5).abs() < 2e-6),
            "{fit:?}"
        );
        // A hemisphere's points fit too; a plane's do not.
        let cap: Vec<Point3> = pts.iter().copied().filter(|p| p.z > C.z).collect();
        assert!(fit_sphere(&cap).is_some());
        let flat: Vec<Point3> = (0..20)
            .map(|i| Vec3::new(f64::from(i), f64::from(i * i % 7), 1.0))
            .collect();
        assert_eq!(fit_sphere(&flat), None);
        assert_eq!(fit_sphere(&pts[..3]), None);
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
