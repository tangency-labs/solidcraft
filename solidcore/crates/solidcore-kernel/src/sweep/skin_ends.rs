//! Not upstream: a skin that leaves an end section along a given direction, each point as far
//! as its own way to the next section asks.
//!
//! Upstream's skin with cross-boundary derivatives (`N_CreateSkinSrfBoundaryContinuity`) takes
//! a derivative strip per end and, for a direction alone (`NL_G1`), one length for the whole
//! section: the chordal length of the skin along the section's ends. Where two parts of a
//! section are near the next section and far from it, that one length is too long for the near
//! part: the skin runs past the next section there and turns back.
//!
//! [`skin_with_end_tangents`] gives every control point of the end section its own length.
//! With the sections made compatible, control point `j` of the end section `P[j]` and of its
//! neighbour `Q[j]` are the ends of one row of the skin across the sections, and the skin leaves
//! `P[j]` with the derivative
//!
//! ```text
//! D[j] = weight * |Q[j] - P[j]| / dt * direction
//! ```
//!
//! `dt` the step of the skinning parameter between the two sections. `|Q[j] - P[j]| / dt` is
//! the speed of the straight row from `P[j]` to `Q[j]`, so a weight of 1 along the row's own
//! direction is that straight row, and between two sections on parallel planes, one square
//! above the other, a row stays between the planes for every weight up to 3 at both ends (its
//! Bezier points then lie between them). In homogeneous coordinates the strip's rows are
//! `(w P, w)` and `(w (P + D), w)`, so the derivative of the weight across the end is zero and
//! the skin's derivative there is `sum R[j](v) D[j]`, `R` the section's rational basis: along
//! `direction` at every point of the section, never only at the control points.
//!
//! A control point of a circle's arc between the arc's ends lies off the circle, farther from
//! its partner than the points of the arc are, so by that rule the wall leaves faster between
//! the arcs' ends than at them: creased at the ends, and not round between two circles about
//! one axis. Where the end section and its neighbour are each arcs of one circle, the speed is
//! therefore measured between points of the curves (`end_speeds`), and the skin between such
//! circles is a surface of revolution. [`EndTangent::by_control_points`] keeps the first rule.
//!
//! Every end condition is a field: one homogeneous derivative across the end section per
//! control point of the compatible section (`skin_through_fields`, the one strip builder). The
//! fields go to the interpolation of each column of control points with its end derivatives
//! (the knot vector and the column solve `N_CreateSkinSrfBoundaryContinuity` takes for `NL_C1`
//! data, shared with it: `p5::skin_knots`, `p5::skin_column`), at the skinning parameters the
//! lengths were measured with. P5 itself takes derivative strips, not derivative curves, so the
//! fields go to those two steps directly rather than through a strip.
//!
//! A [`Leave`] measures an end against the skin with no condition there: its derivative across
//! the section, turned about the section's tangent and scaled ([`skin_leaving`]). Both ends are
//! conditioned, the skin is cubic across the sections on today's parameters, and at angle 0 and
//! strength 1 it is today's skin.
//!
//! A skin of planar sections takes its directions from the sections' planes ([`SkinEnd`],
//! [`end_tangents_of`]): square to the end section's plane, on the side the next section's
//! centre is on. A centre within the body's tolerance of that plane is in it, and the end has
//! no side to leave to: that is refused, never guessed.
//!
//! A square end can hold more than the direction ([`EndTangent::order`]): order 2 also asks
//! the second derivative across the section to vanish, order 3 the third as well. Each row of
//! the skin then leaves its section along `direction` and, near the section, is
//! `P + v l(u) direction + O(v^(order+1))`: up to a change of parameter it is the straight
//! prism `P + t direction` through the section to that order, so the skin meets that prism
//! (an extrusion of the section square to its plane) with G2 or G3, exactly (Peters,
//! "Geometric continuity", in the Handbook of CAGD, 2002: contact of order k is equality of
//! derivatives up to k after a regular change of parameter). The homogeneous derivatives are
//! `(w D, 0)`, `0` and `0`, so the weight's derivatives across the end vanish too and the
//! Euclidean ones are those. Each column is the B-spline Hermite interpolant of its points and
//! those derivatives ([`skin_through_hermite`]): degree `max(3, order + 1)` across the sections,
//! its knots averaged from the parameters with each end's repeated once per derivative (the
//! averaging of Piegl and Tiller, The NURBS Book, 9.2.2, extended to repeated parameters as de
//! Boor, A Practical Guide to Splines, XIII, does for osculatory data), which keeps the
//! Schoenberg-Whitney conditions, so the system has one solution. Order 1 at both ends is the
//! skin with end tangents as it always was.
//!
//! | Rust                        | Upstream |
//! |-----------------------------|----------|
//! | [`EndTangent`]              | (none)   |
//! | [`skin_with_end_tangents`]  | (none; builds the `der`, `ts` of `N_CreateSkinSrfBoundaryContinuity`) |
//! | [`skin_through_hermite`], [`hermite_knots`], [`SQUARE_MOST_ORDER`] | (none) |
//! | [`skinned_surface_with_end_tangents`] | (none; the conversions of `CreateSkinnedSurface`) |
//! | [`SkinEnd`], [`end_tangents_of`], [`open_end_tangents`] | (none) |
//! | [`Leave`], [`skin_leaving`], [`skinned_surface_leaving`] | (none) |
//! | [`AngleFrame`], [`smooth`], [`GAUSS_8`], [`span_swept`] | (none) |

use crate::error::{sweep::SweepFailure, Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, EFF_ZERO_RAD};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p1::create_nlib_curve;
use crate::nurbs::crv_basic::{cross_bound_deriv_crv_non_rat_srf, Boundary, Curve};
use crate::nurbs::crv_fit::p1::{DataDir, ParamMethod};
use crate::nurbs::crv_fit::p2::{calc_matrix, MatrixEnds};
use crate::nurbs::crv_tool::p2::{
    make_compatible_knot_tol_mapped, make_compatible_knots_resolved_mapped, KnotMap,
};
use crate::nurbs::geom::dist_pt_pt;
use crate::nurbs::knots::{KnotVector, Side};
use crate::nurbs::math::{gamma, CPoint, MatrixType, RealMatrix, MODEL_TOL, NOW, NOZ};
use crate::nurbs::srf_adv::p5::{matrix_ends, skin_column, skin_knots};
use crate::nurbs::srf_basic::{Direction, Surface};
use crate::nurbs::srf_fit::interp_params;
use crate::nurbs::srf_tool::p4::remove_knots_constrained;
use cad_geom::interval::{round_up, Ivl};

const OP: &str = "sweep::skin_ends::skin_with_end_tangents";

/// The eight-point Gauss-Legendre rule on `[-1, 1]`.
pub const GAUSS_8: [(f64, f64); 8] = [
    (-0.960_289_856_497_536_3, 0.101_228_536_290_376_26),
    (-0.796_666_477_413_626_7, 0.222_381_034_453_374_47),
    (-0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (-0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (0.796_666_477_413_626_7, 0.222_381_034_453_374_47),
    (0.960_289_856_497_536_3, 0.101_228_536_290_376_26),
];

/// Whether two derivatives meet without a corner: both of some length, turning by no more than
/// the kernel's angular zero.
#[must_use]
pub fn smooth(arrives: Vec3, leaves: Vec3) -> bool {
    let (la, ll) = (arrives.length(), leaves.length());
    if !(la > 0.0 && ll > 0.0) {
        return false;
    }
    let cos = arrives.dot(leaves) / (la * ll);
    let sin = arrives.cross(leaves).length() / (la * ll);
    cos > 0.0 && sin <= EFF_ZERO_RAD
}

/// How a skin leaves an end section: along `direction`, each control point with `weight` times
/// the speed of its straight row to the next section.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndTangent {
    /// The direction the skin runs on in at this section (from the first section into the
    /// skin, into the last section from the skin); its length does not count.
    pub direction: Vec3,
    /// The length of the derivative over the speed of the straight row (above 0; 1 is that
    /// speed).
    pub weight: f64,
    /// How many derivatives across the section the end fixes, 1 to [`SQUARE_MOST_ORDER`]: 1
    /// the first alone (the direction, G1); 2 also a second derivative of 0 (no bend across
    /// the section: G2 to the straight prism through it along `direction`); 3 also a third of
    /// 0 (G3 to that prism).
    pub order: usize,
    /// The draft (radians, within [`DRAFT_MOST_ANGLE`] either way): how far each point's
    /// direction turns from `direction` towards the section's outward normal in its plane, on
    /// the way into the skin, so that the skin leaves along the section's drafted extrusion
    /// (its lines along planes, its circle arcs along cones about their centres;
    /// [`SkinEnd::Drafted`]). 0 leaves along `direction` everywhere.
    pub angle: f64,
    /// The speeds are measured between control points on circles too, as before
    /// tangency-labs/solidcraft#38055: for a caller that keeps the shape of a loft it made then.
    /// No effect on other sections, nor with a draft.
    pub by_control_points: bool,
}

/// The largest draft a [`SkinEnd::Drafted`] end takes either way: 85 degrees, in radians.
pub const DRAFT_MOST_ANGLE: f64 = 85.0 * std::f64::consts::PI / 180.0;

/// The most derivatives across a section an [`EndTangent`] fixes: G3.
pub const SQUARE_MOST_ORDER: usize = 3;

/// The largest angle a [`Leave`] turns by either way: 85 degrees, in radians.
pub const LEAVE_MOST_ANGLE: f64 = 85.0 * std::f64::consts::PI / 180.0;
/// A [`Leave`]'s strength is below this (and above 0): at 3 on both ends of a two-section
/// skin the derivative across it vanishes half way, past 3 the skin folds back.
pub const LEAVE_STRENGTH_BELOW: f64 = 3.0;

/// How a skin leaves an end section, measured against the skin through the sections with no
/// condition there (today's skin): its derivative across the section `D0` at each control
/// point turned by `angle` about the section's tangent and scaled by `strength`
/// ([`skin_leaving`]). `(0, 1)` is today's skin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Leave {
    /// The angle (radians, within [`LEAVE_MOST_ANGLE`] either way) the leaving direction turns
    /// by about the section's tangent: positive from the section plane's normal towards the
    /// section's outward normal in its plane. Not 0 only on a section that lies in a plane.
    pub angle: f64,
    /// The derivative's length over today's (above 0, below [`LEAVE_STRENGTH_BELOW`]).
    pub strength: f64,
}

impl Default for Leave {
    fn default() -> Self {
        Self {
            angle: 0.0,
            strength: 1.0,
        }
    }
}

impl Leave {
    /// Whether it leaves as today's skin does: angle 0 and strength 1.
    #[must_use]
    pub fn is_default(&self) -> bool {
        self.angle == 0.0 && self.strength == 1.0
    }
}

/// How far a skin's sections come matched, wound and started alike
/// ([`crate::sweep::loft_sections::match_loft_section_runs`]) (not upstream).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SectionMatch {
    /// Not matched: the skin starts the sections itself.
    #[default]
    Unmatched,
    /// Matched, and kept where a section's plane turns from the one before without facing back
    /// from it. A full circle has no corner to pair: it, the loop after it, and every other
    /// section are started as [`SectionMatch::Unmatched`] ones are.
    Turns,
    /// Matched: every start and every winding is kept as given, circles included.
    All,
}

/// Where a skin starts each closed section (not upstream).
///
/// [`SkinStarts::default`] aligns a section whose plane turns from the one before (or faces
/// back from it) with that section, comparing turning planes with their centroids superposed
/// by the least rotation between their normals. A loop that is one full circle, after one on a
/// parallel section, is started at the angle the circle before starts at, so the wall between
/// them does not twist (tangency-labs/solidcraft#33724).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkinStarts {
    /// Which sections come matched and keep their starts.
    pub matched: SectionMatch,
    /// Unless `matched` is [`SectionMatch::All`]: a full circle after a full circle on a parallel section is
    /// started at the angle the circle before starts at (`true`, the default). `false` keeps
    /// each circle's start where it was drawn from, so a ruled skin between two circles drawn
    /// from angles a quarter turn apart joins the point at angle θ on one to θ + 90° on the
    /// other: a hyperboloid of one sheet, not a cylinder.
    pub align_circle_seams: bool,
    /// The sections are spaced as before #33625, by the distances between their homogeneous
    /// control points, which moves a skin through arcs or conics with where it lies: for a
    /// caller that keeps the shape of a loft it made then. No effect where the sections are
    /// spaced by their planes, nor through sections of plain (not rational) curves.
    pub homogeneous_spacing: bool,
}

impl SkinStarts {
    /// Sections matched and started alike: every start kept.
    pub const MATCHED: Self = Self {
        matched: SectionMatch::All,
        align_circle_seams: true,
        homogeneous_spacing: false,
    };
}

impl Default for SkinStarts {
    fn default() -> Self {
        Self {
            matched: SectionMatch::Unmatched,
            align_circle_seams: true,
            homogeneous_spacing: false,
        }
    }
}

/// How a skin of planar sections leaves an end section.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum SkinEnd {
    /// As the interpolation through the sections runs: no condition.
    #[default]
    Free,
    /// Square to the section's plane, towards the side the next section is on, each point
    /// with `weight` times the speed of its straight row to the next section
    /// ([`EndTangent::weight`]), and with `order` derivatives across the section fixed
    /// ([`EndTangent::order`]): 1 tangent to the section's prism square to its plane, 2 with
    /// its curvature, 3 with its change of curvature.
    Square {
        /// The length of the derivative over the speed of the straight row (above 0).
        weight: f64,
        /// The derivatives across the section fixed, 1 to [`SQUARE_MOST_ORDER`].
        order: usize,
        /// Between circles, as before #38055 ([`EndTangent::by_control_points`]).
        by_control_points: bool,
    },
    /// Along the section's drafted extrusion: each straight piece of the section leaves along
    /// the plane through it that leans `angle` (radians) from square to the section's plane,
    /// outward from the section's inside (positive) or in over it (negative), on the way into
    /// the skin; each circle arc along the cone about its centre that leans so. The
    /// derivatives across the section, the weight and `order` are those of
    /// [`SkinEnd::Square`], with one length for the whole section (the weight times the mean
    /// speed of the rows to the next section): the skin meets the drafted extrusion with G1,
    /// G2 or G3 exactly. Only for one closed loop of lines and circle arcs, whose corners join
    /// two lines or are smooth ([`EndTangent::angle`]); at 0 it is [`SkinEnd::Square`].
    Drafted {
        /// The draft, radians, within [`DRAFT_MOST_ANGLE`] either way.
        angle: f64,
        /// The length of the derivative over the mean speed of the straight rows (above 0).
        weight: f64,
        /// The derivatives across the section fixed, 1 to [`SQUARE_MOST_ORDER`].
        order: usize,
    },
    /// Today's derivative across the section turned and scaled ([`Leave`]). Where either end
    /// is a leave that is not the default, both ends are conditioned (a free end as the
    /// default leave), cubic across the sections ([`skin_leaving`]); with every leave the
    /// default the skin is the free one.
    Leave(Leave),
}

/// The end tangents `ends` ask for of a skin whose sections lie on planes: `sections` each
/// section's plane as a point of it (its loops' centre) and its unit normal, either way round,
/// `None` for a section that is not planar. A [`SkinEnd::Square`] end leaves along its plane's
/// normal turned to the side the neighbouring section's centre is on (for the last section:
/// away from the one before it).
///
/// # Errors
///
/// `InvalidInput` for a square end without two sections, an end section or its neighbour that
/// is not planar, and a neighbour's centre within `tol` of the end section's plane (or not
/// comparable with it): the end has no side to leave to.
pub(crate) fn end_tangents_of(
    sections: &[Option<(Point3, Vec3)>],
    ends: [SkinEnd; 2],
    tol: f64,
) -> Result<[Option<EndTangent>; 2]> {
    const OP: &str = "sweep::skin_ends::end_tangents_of";
    let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
    let plane = |i: Option<usize>| -> Result<(Point3, Vec3)> {
        i.and_then(|i| sections.get(i))
            .copied()
            .flatten()
            .ok_or_else(|| bad("an end square to its section needs planar sections"))
    };
    let last = sections.len().checked_sub(1);
    let before_last = last.and_then(|l| l.checked_sub(1));
    let one = |end: SkinEnd, at: Option<usize>, beside: Option<usize>, arriving: bool| {
        let (weight, order, angle) = match end {
            SkinEnd::Square { weight, order, .. } => (weight, order, 0.0),
            SkinEnd::Drafted {
                angle,
                weight,
                order,
            } => (weight, order, angle),
            SkinEnd::Free | SkinEnd::Leave(_) => return Ok(None),
        };
        let (centre, normal) = plane(at)?;
        let (other, _) = plane(beside)?;
        // The height of the neighbour's centre over the end section's plane; the skin runs
        // from the first section to its neighbour, and from the neighbour into the last.
        let run = if arriving {
            centre - other
        } else {
            other - centre
        };
        let side = normal.dot(run);
        // (written to accept: NaN fails both comparisons)
        let direction = if side > tol {
            normal
        } else if side < -tol {
            -normal
        } else {
            return Err(bad(
                "the next section's centre lies in the end section's plane: no side to leave to",
            ));
        };
        Ok(Some(EndTangent {
            direction,
            weight,
            order,
            angle,
            by_control_points: matches!(
                end,
                SkinEnd::Square {
                    by_control_points: true,
                    ..
                }
            ),
        }))
    };
    let [start, end] = ends;
    Ok([
        one(start, Some(0), Some(1), false)?,
        one(end, last, before_last, true)?,
    ])
}

/// Certified plane and control-hull diameter of a B-spline section curve within `tol`, or `None`
/// when the curve is not planar or spans no unique plane (a straight line or a point).
///
/// The plane is certified on the curve's Euclidean control hull with per-component rounding
/// ([`crate::curve::plane_of::plane_of_points`]).
///
/// # Errors
///
/// Cancellation via `k.check_cancelled`, those of [`BSplineCurve::nurb_ref`] and
/// [`crate::curve::plane_of::plane_of_points`], and `InvalidInput` for a non-positive weight.
fn curve_plane_and_size(
    k: &Kernel,
    curve: &BSplineCurve,
    tol: f64,
) -> Result<Option<(crate::curve::plane_of::PlaneOf, Vec3, f64)>> {
    const OP_PLANE: &str = "sweep::skin_ends::curve_section_plane";
    let nurb = curve.nurb_ref()?;
    let cpts = nurb.cpts();
    let mut points = Vec::new();
    for cp in cpts {
        k.check_cancelled(OP_PLANE)?;
        let z = if cp.z == NOZ { 0.0 } else { cp.z };
        if cp.w == NOW {
            points.push((Point3::new(cp.x, cp.y, z), Vec3::ZERO));
        } else {
            if !(cp.w.is_finite() && cp.w > 0.0) {
                return Err(SolidError::invalid_input(OP_PLANE, "a weight not positive"));
            }
            let q = Point3::new(cp.x / cp.w, cp.y / cp.w, z / cp.w);
            let e = Vec3::new(
                gamma(1) * q.x.abs(),
                gamma(1) * q.y.abs(),
                gamma(1) * q.z.abs(),
            );
            points.push((q, e));
        }
    }
    let Some(plane) = crate::curve::plane_of::plane_of_points(&points, tol)? else {
        return Ok(None);
    };
    let origin_err = points.first().map_or(Vec3::ZERO, |&(_, e)| e);
    let size = points.iter().fold(0.0_f64, |m, &(p, _)| {
        let d = (p - plane.origin).length();
        if d.is_finite() {
            m.max(d)
        } else {
            m
        }
    });
    Ok(Some((plane, origin_err, size)))
}

/// Certified plane and arc-length centroid interval box of a B-spline section curve, narrowed to
/// `target_radius` in the curve's own frame, or `None` when the curve is not planar or spans no
/// unique plane.
#[cfg(test)]
fn curve_section_plane_box(
    k: &Kernel,
    curve: &BSplineCurve,
    tol: f64,
    target_radius: f64,
) -> Result<Option<([Ivl; 3], Vec3)>> {
    let Some((plane, _, _)) = curve_plane_and_size(k, curve, tol)? else {
        return Ok(None);
    };
    let centre_box =
        crate::curve::length_bound::bspline_centroid_enclosure(k, curve, target_radius)?
            .world_box()?;
    Ok(Some((centre_box, plane.normal)))
}

/// The end tangents `ends` ask for of a skin whose sections are B-spline curves (`profiles`,
/// without planar faces: open profiles or non-planar wires), certified against `tol`.
///
/// Each active end section and its neighbour must lie in a unique certified plane
/// ([`crate::curve::plane_of::plane_of_points`]). The leaving side is decided by a certified
/// interval enclosure of the neighbour's arc-length centroid height over the end section's
/// certified plane origin ([`crate::curve::length_bound::bspline_centroid_enclosure`]): first at
/// coarse width `1e-4` of the neighbour's size, refined to `0.05 * tol` only when the enclosure
/// straddles `±tol`. A side not proved past `±tol` is refused, never guessed.
///
/// # Errors
///
/// Cancellation via `k.check_cancelled`, malformed/hostile curve errors (non-positive weights,
/// non-finite coordinates, overflow), and the refusals of [`end_tangents_of`].
pub(crate) fn open_end_tangents(
    k: &Kernel,
    profiles: &[BSplineCurve],
    ends: [SkinEnd; 2],
    tol: f64,
) -> Result<[Option<EndTangent>; 2]> {
    const OP_END: &str = "sweep::skin_ends::end_tangents_of";
    const COARSE_SHARE: f64 = 1e-4;
    struct CachedSection {
        idx: usize,
        plane: crate::curve::plane_of::PlaneOf,
        origin_err: Vec3,
        size: f64,
        centroid: Option<(crate::curve::length_bound::CentroidEnclosure, bool)>,
    }
    let bad = |reason: &'static str| SolidError::invalid_input(OP_END, reason);
    let needs_plane = |e: SkinEnd| matches!(e, SkinEnd::Square { .. } | SkinEnd::Drafted { .. });
    let [start_end, end_end] = ends;
    if !needs_plane(start_end) && !needs_plane(end_end) {
        return Ok([None, None]);
    }
    let last = profiles.len().checked_sub(1);
    let before_last = last.and_then(|l| l.checked_sub(1));
    // Cache certified plane, origin rounding, size, and optional neighbour centroid (at most 4).
    let mut cache: Vec<CachedSection> = Vec::new();
    let get_plane = |cache: &mut Vec<CachedSection>, idx: Option<usize>| -> Result<usize> {
        let Some(idx) = idx else {
            return Err(bad("an end square to its section needs planar sections"));
        };
        if let Some(pos) = cache.iter().position(|entry| entry.idx == idx) {
            return Ok(pos);
        }
        let Some(profile) = profiles.get(idx) else {
            return Err(bad("an end square to its section needs planar sections"));
        };
        let Some((plane, origin_err, size)) = curve_plane_and_size(k, profile, tol)? else {
            return Err(bad("an end square to its section needs planar sections"));
        };
        let pos = cache.len();
        cache.push(CachedSection {
            idx,
            plane,
            origin_err,
            size,
            centroid: None,
        });
        Ok(pos)
    };
    let ensure_centroid = |cache: &mut Vec<CachedSection>,
                           pos: usize,
                           fine_needed: bool|
     -> Result<crate::curve::length_bound::CentroidEnclosure> {
        let Some(entry) = cache.get_mut(pos) else {
            return Err(bad("an end square to its section needs planar sections"));
        };
        let fine = 0.05 * tol;
        if let Some((enc, is_fine)) = entry.centroid {
            if !fine_needed || is_fine {
                return Ok(enc);
            }
        }
        let Some(profile) = profiles.get(entry.idx) else {
            return Err(bad("an end square to its section needs planar sections"));
        };
        let target = if fine_needed {
            fine
        } else {
            (COARSE_SHARE * entry.size).max(fine)
        };
        let enc = crate::curve::length_bound::bspline_centroid_enclosure(k, profile, target)?;
        entry.centroid = Some((enc, fine_needed || target <= fine));
        Ok(enc)
    };
    let signed_height = |plane_origin: Point3,
                         plane_origin_err: Vec3,
                         normal: Vec3,
                         other_c: crate::curve::length_bound::CentroidEnclosure,
                         arriving: bool| {
        let axis_diff = |bo: f64, be: f64, ao: f64, ae: f64, bl: Ivl| {
            let mut d = Ivl::from(bo) - Ivl::from(ao);
            let err = round_up(be + ae);
            if !err.is_finite() {
                return Ivl::whole();
            }
            if err > 0.0 {
                d = d + Ivl::checked(-err, err);
            }
            d + bl
        };
        let [bx, by, bz] = other_c.rel;
        let dx = axis_diff(
            other_c.origin.x,
            other_c.origin_err.x,
            plane_origin.x,
            plane_origin_err.x,
            bx,
        );
        let dy = axis_diff(
            other_c.origin.y,
            other_c.origin_err.y,
            plane_origin.y,
            plane_origin_err.y,
            by,
        );
        let dz = axis_diff(
            other_c.origin.z,
            other_c.origin_err.z,
            plane_origin.z,
            plane_origin_err.z,
            bz,
        );
        let h = dx.mul_f64(normal.x) + dy.mul_f64(normal.y) + dz.mul_f64(normal.z);
        if arriving {
            h.mul_f64(-1.0)
        } else {
            h
        }
    };
    let mut one = |end: SkinEnd, at: Option<usize>, beside: Option<usize>, arriving: bool| {
        let (weight, order, angle) = match end {
            SkinEnd::Square { weight, order, .. } => (weight, order, 0.0),
            SkinEnd::Drafted {
                angle,
                weight,
                order,
            } => (weight, order, angle),
            SkinEnd::Free | SkinEnd::Leave(_) => return Ok(None),
        };
        let p_at = get_plane(&mut cache, at)?;
        let p_beside = get_plane(&mut cache, beside)?;
        let (plane_origin, plane_origin_err, normal) = {
            let Some(entry_at) = cache.get(p_at) else {
                return Err(bad("an end square to its section needs planar sections"));
            };
            (
                entry_at.plane.origin,
                entry_at.origin_err,
                entry_at.plane.normal,
            )
        };
        let beside_c = ensure_centroid(&mut cache, p_beside, false)?;
        let mut side = signed_height(plane_origin, plane_origin_err, normal, beside_c, arriving);
        // If the coarse enclosure straddles ±tol, refine the neighbour centroid before deciding.
        let straddles = !(side.lo > tol || side.hi < -tol || (side.lo >= -tol && side.hi <= tol));
        if straddles {
            let beside_fine = ensure_centroid(&mut cache, p_beside, true)?;
            side = signed_height(
                plane_origin,
                plane_origin_err,
                normal,
                beside_fine,
                arriving,
            );
        }
        let direction = if side.lo > tol {
            normal
        } else if side.hi < -tol {
            -normal
        } else {
            return Err(bad(
                "the next section's centre lies in the end section's plane: no side to leave to",
            ));
        };
        Ok(Some(EndTangent {
            direction,
            weight,
            order,
            angle,
            by_control_points: matches!(
                end,
                SkinEnd::Square {
                    by_control_points: true,
                    ..
                }
            ),
        }))
    };
    Ok([
        one(start_end, Some(0), Some(1), false)?,
        one(end_end, last, before_last, true)?,
    ])
}

/// The leaves `ends` ask for: `None` where no end is a [`SkinEnd::Leave`] other than the
/// default (the skin is then the one without them), otherwise both ends' leaves (a free end
/// the default).
///
/// # Errors
///
/// `InvalidInput` for a leave beside a [`SkinEnd::Square`] end.
pub(crate) fn leaves_of(ends: [SkinEnd; 2]) -> Result<Option<[Leave; 2]>> {
    let asked = ends
        .iter()
        .any(|e| matches!(e, SkinEnd::Leave(l) if !l.is_default()));
    if !asked {
        return Ok(None);
    }
    let mut out = [Leave::default(); 2];
    for (slot, end) in out.iter_mut().zip(ends) {
        match end {
            SkinEnd::Leave(l) => *slot = l,
            SkinEnd::Free => {}
            SkinEnd::Square { .. } | SkinEnd::Drafted { .. } => {
                return Err(SolidError::invalid_input(
                    "sweep::skin_ends::leaves_of",
                    "an end square to its section beside an end with an angle or strength",
                ))
            }
        }
    }
    Ok(Some(out))
}

/// [`skin_with_end_tangents`] through B-spline `cross_sections`, which become the skin's
/// isoparameter curves the way [`BSplineSurface::create_skinned_surface`]'s do by default
/// (`SurfParamType::U`), `approx_tol` its `es`; with `want_maps` also where each section's
/// knots went in the skin's knots along the sections ([`KnotMap`], one per section).
///
/// # Errors
///
/// Those of [`skin_with_end_tangents`] and of the curves' conversion.
pub(crate) fn skinned_surface_with_end_tangents(
    cross_sections: &[BSplineCurve],
    ends: [Option<EndTangent>; 2],
    degree: usize,
    approx_tol: f64,
    section_params: Option<&[f64]>,
    homogeneous_spacing: bool,
    want_maps: bool,
) -> Result<(BSplineSurface, Option<Vec<Option<KnotMap>>>)> {
    let mut curves: Vec<Curve> = cross_sections
        .iter()
        .map(create_nlib_curve)
        .collect::<Result<_>>()?;
    let mut maps: Option<Vec<Option<KnotMap>>> = want_maps.then(|| {
        curves
            .iter()
            .map(|c| Some(KnotMap::identity(c.knots())))
            .collect()
    });
    let skin = skin_with_end_tangents(
        &mut curves,
        ends,
        degree,
        approx_tol,
        Direction::U,
        section_params,
        homogeneous_spacing,
        maps.as_deref_mut(),
    )?;
    Ok((BSplineSurface::from_gw_nurb(&skin), maps))
}

/// [`skin_leaving`] through B-spline `cross_sections`, `natural` today's skin through them
/// (made as [`BSplineSurface::create_skinned_surface`] makes it, with no end condition, at the
/// parameters `section_params` or chord-length ones when `None`), as
/// [`skinned_surface_with_end_tangents`] takes them.
///
/// # Errors
///
/// Those of [`skin_leaving`] and of the curves' conversion; `PortInvariant` for a `natural`
/// with no NURB.
pub(crate) fn skinned_surface_leaving(
    cross_sections: &[BSplineCurve],
    natural: &BSplineSurface,
    leaves: [Leave; 2],
    approx_tol: f64,
    section_params: Option<&[f64]>,
    homogeneous_spacing: bool,
    want_maps: bool,
) -> Result<(BSplineSurface, Option<Vec<Option<KnotMap>>>)> {
    let today = natural.gw_nurb().ok_or(SolidError::PortInvariant {
        operation: OP_LEAVE,
        reason: "today's skin was made from its NURB and has one",
    })?;
    let mut curves: Vec<Curve> = cross_sections
        .iter()
        .map(create_nlib_curve)
        .collect::<Result<_>>()?;
    let mut maps: Option<Vec<Option<KnotMap>>> = want_maps.then(|| {
        curves
            .iter()
            .map(|c| Some(KnotMap::identity(c.knots())))
            .collect()
    });
    let skin = skin_leaving(
        &mut curves,
        today,
        leaves,
        approx_tol,
        section_params,
        homogeneous_spacing,
        maps.as_deref_mut(),
    )?;
    Ok((BSplineSurface::from_gw_nurb(&skin), maps))
}

/// The sections made ready for a skin with end conditions as the skin without them makes
/// them: 3D, rational all or none, compatible (and `maps` composed with where each section's
/// knots went); and their skinning parameters: `params` (one per section, from 0 to 1) or,
/// with `None`, the chord-length parameters of the compatible control points. `riders` are
/// made ready with them and take no part in the parameters: a curve on the knots and weights
/// of a section goes through exactly the steps that section does (each step a linear map of
/// a curve's homogeneous control points given its knots), so it stays on the section's
/// compatible knots, the same linear image of the new control points ([`drafted_rider`]).
///
/// With `exact` the curves are made compatible on the union of their knots, so each stays the
/// curve it was (not upstream, SolidCraft #15863), except that knots of different sections
/// closer than the kernel's knot resolution (`EFF_ZERO_PARAM`) become the least of them
/// ([`make_compatible_knots_resolved_mapped`]): a B-spline surface keeps no two distinct knots
/// that close, so the skin keeps the knots it is made on. Without `exact` they are made as
/// upstream's `N_CrvsMakeCompatibleKnotTol` makes them, which moves distinct knots of different
/// sections within a thousandth of the range to one value and keeps the control points: every
/// such section changes shape (by 33 µm on the six ellipses of #15863), and the skin passes
/// through the changed sections. The union keeps short spans that upstream's tolerance merges.
pub(super) fn prepared(
    cur: &mut [Curve],
    params: Option<&[f64]>,
    maps: Option<&mut [Option<KnotMap>]>,
    riders: &mut Vec<Curve>,
    exact: bool,
    homogeneous_spacing: bool,
) -> Result<Vec<f64>> {
    let compatible = |all: &mut [Curve], maps: Option<&mut [Option<KnotMap>]>| {
        if exact {
            make_compatible_knots_resolved_mapped(all, maps)
        } else {
            make_compatible_knot_tol_mapped(all, 0.0, maps)
        }
    };
    let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
    let sections = cur.len();
    let mut all: Vec<Curve> = cur.iter().cloned().chain(std::mem::take(riders)).collect();
    for c in &mut all {
        if !c.is_3d() {
            c.to_3d();
        }
        if c.is_rational() {
            c.prune_rat(false);
        }
    }
    if all.iter().any(Curve::is_rational) {
        for c in &mut all {
            if !c.is_rational() {
                c.non_rat_to_rat();
            }
        }
    }
    if all.len() == sections {
        compatible(&mut all, maps)?;
    } else {
        // (the riders map nowhere: the maps are the sections')
        let mut every: Option<Vec<Option<KnotMap>>> = maps.as_ref().map(|m| {
            m.iter()
                .cloned()
                .chain(std::iter::repeat_n(None, all.len() - sections))
                .collect()
        });
        compatible(&mut all, every.as_deref_mut())?;
        if let (Some(maps), Some(every)) = (maps, every) {
            for (to, from) in maps.iter_mut().zip(every) {
                *to = from;
            }
        }
    }
    let mut all = all.into_iter();
    for c in cur.iter_mut() {
        *c = all
            .next()
            .ok_or_else(|| bad("the sections are not compatible"))?;
    }
    riders.extend(all);
    let ts: Vec<f64> = match params {
        Some(p) if p.len() == cur.len() => p.to_vec(),
        Some(_) => return Err(bad("one skinning parameter for each section")),
        None if homogeneous_spacing => crate::nurbs::srf_adv::p4::homogeneous_params(cur)?,
        None => {
            if let Some(pts) = crate::nurbs::srf_adv::p4::skin_sample_grid(cur)? {
                interp_params(&pts, ParamMethod::ChordLength, DataDir::U)?
            } else {
                let net: Vec<Vec<CPoint>> = cur.iter().map(|c| c.cpts().to_vec()).collect();
                interp_params(&net, ParamMethod::ChordLength, DataDir::U)?
            }
        }
    };
    if ts.len() != cur.len() {
        return Err(bad("one skinning parameter for each section"));
    }
    Ok(ts)
}

/// The skin through B-spline `cross_sections` whose first and last ends, as `ends` asks, leave
/// toward their neighbouring sections (the chord end condition, not upstream: SolidCraft
/// #15863), the others free: at the first section each control point's derivative across it is
/// the step to the same control point of the second section over their parameters' step, at
/// the last the step from the one before, homogeneous. The sections are made compatible on the
/// union of their knots ([`prepared`] exactly, at the kernel's knot resolution), so the skin
/// passes through each section as it was and its ends are its end sections; the surface is
/// wrapped on the sections' knots it was made on (no two distinct ones closer than that
/// resolution, which the wrap's knot fix-up would move), and the maps say where they are. At `section_params`
/// or, with `None`, the chord-length
/// parameters (as before #33625 with `homogeneous_spacing`); `degree`, `approx_tol` and
/// `want_maps` as
/// [`skinned_surface_with_end_tangents`] takes them.
///
/// The free skin's ends follow its interpolant, which on sections that step far sideways for a
/// small step along their normal can leave an end section backwards; here such an end leaves
/// along the straight step to its neighbour, which moves on from the end section's plane
/// wherever the neighbour lies beyond it.
///
/// # Errors
///
/// Named [`SweepFailure`] causes of class `InvalidInput`: fewer than two sections
/// ([`SweepFailure::LoftChordEndSections`]), no parameter step between an end section and its
/// neighbour ([`SweepFailure::LoftChordEndNoStep`]), a leaving derivative that is not finite
/// ([`SweepFailure::LoftChordEndNotFinite`]); a [`SweepFailure::Defect`] for compatible
/// sections that do not pair control point for control point; those of the curves'
/// conversion, [`prepared`] and [`skin_through_fields`].
pub(crate) fn skinned_surface_with_chord_ends(
    cross_sections: &[BSplineCurve],
    ends: [bool; 2],
    degree: usize,
    approx_tol: f64,
    section_params: Option<&[f64]>,
    homogeneous_spacing: bool,
    want_maps: bool,
) -> Result<(BSplineSurface, Option<Vec<Option<KnotMap>>>)> {
    let sections = cross_sections.len();
    if sections < 2 {
        return Err(SolidError::sweep(
            OP,
            SweepFailure::LoftChordEndSections { sections },
        ));
    }
    let mut curves: Vec<Curve> = cross_sections
        .iter()
        .map(create_nlib_curve)
        .collect::<Result<_>>()?;
    let mut maps: Option<Vec<Option<KnotMap>>> = want_maps.then(|| {
        curves
            .iter()
            .map(|c| Some(KnotMap::identity(c.knots())))
            .collect()
    });
    let ts = prepared(
        &mut curves,
        section_params,
        maps.as_deref_mut(),
        &mut Vec::new(),
        true,
        homogeneous_spacing,
    )?;
    // (two sections or more, checked above; [`prepared`] keeps one curve per section)
    let k = sections.saturating_sub(1);
    // The step from section `from` to section `to` at end `end`, control point by control
    // point, over their parameters' step.
    let chord = |end: usize, from: usize, to: usize| -> Result<Vec<CPoint>> {
        let (Some(a), Some(b), Some(ta), Some(tb)) =
            (curves.get(from), curves.get(to), ts.get(from), ts.get(to))
        else {
            return Err(SolidError::sweep_defect(
                OP,
                "the prepared sections or their parameters are fewer than the sections given",
            ));
        };
        let dt = tb - ta;
        if !(dt > 0.0 && dt.is_finite()) {
            return Err(SolidError::sweep(
                OP,
                SweepFailure::LoftChordEndNoStep { end },
            ));
        }
        if a.cpts().len() != b.cpts().len() {
            return Err(SolidError::sweep_defect(
                OP,
                "sections made compatible do not have the same number of control points",
            ));
        }
        a.cpts()
            .iter()
            .zip(b.cpts())
            .map(|(p, q)| {
                let d = CPoint::diff(*q, *p).scale(1.0 / dt);
                if [d.x, d.y, d.z].iter().all(|c| c.is_finite()) && (d.w == NOW || d.w.is_finite())
                {
                    Ok(d)
                } else {
                    Err(SolidError::sweep(
                        OP,
                        SweepFailure::LoftChordEndNotFinite { end },
                    ))
                }
            })
            .collect()
    };
    let fields = [
        ends[0].then(|| chord(0, 0, 1)).transpose()?,
        ends[1]
            .then(|| chord(1, k.saturating_sub(1), k))
            .transpose()?,
    ];
    let skin = skin_through_fields(&curves, fields, degree, approx_tol, Direction::U, &ts)?;
    Ok((BSplineSurface::from_gw_nurb(&skin), maps))
}

/// The skin through the compatible sections `cur[0..=k]` at the parameters `ts` that crosses
/// `cur[0]` with the derivative `fields[0]` and `cur[k]` with `fields[1]` (`None`: that end is
/// free): one homogeneous derivative across the section per control point of it, the field's
/// curve on the section's knots. Each column of control points is interpolated with its end
/// derivatives at `ts` (knots by `knot_vector_end_derivs`, or `knot_vector_deriv` for one end),
/// of degree `deg` where the conditions allow it; `es` above 0 removes knots across the
/// sections within it; [`Direction::V`] swaps the result's parameters. The one strip builder
/// of every end condition: [`EndTangent`]s and [`Leave`]s are fields.
fn skin_through_fields(
    cur: &[Curve],
    fields: [Option<Vec<CPoint>>; 2],
    deg: usize,
    es: f64,
    dir: Direction,
    ts: &[f64],
) -> Result<Surface> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
    let k = cur
        .len()
        .checked_sub(1)
        .filter(|k| *k >= 1)
        .ok_or_else(|| bad("a skin with an end condition needs two sections"))?;
    let first = cur.first().ok_or_else(|| bad("an end section"))?;
    let (nc, pc, uc) = (first.n(), first.degree(), first.knots().to_vec());
    if cur.iter().any(|c| c.n() != nc) || ts.len() != k + 1 {
        return Err(bad("the sections are not compatible"));
    }
    for c in cur {
        if c.is_rational() {
            c.weights_are_valid()?;
        }
    }
    let [start, end] = fields;
    if [&start, &end]
        .iter()
        .any(|f| matches!(f, Some(f) if f.len() != nc + 1))
    {
        return Err(bad(
            "one end derivative for each control point of the section",
        ));
    }
    let (d_start, d_end) = (start.is_some(), end.is_some());
    if !(d_start || d_end) {
        return Err(bad("no end condition"));
    }
    let count = usize::from(d_start) + usize::from(d_end);
    // One condition per section and per end: no more degree than they carry.
    let ps = deg.min(k + count);
    let ns = k + count;
    if ns < ps {
        return Err(bad("too few sections for the degree"));
    }
    // The knots and the columns as the skin without these fields chooses them (P5's).
    let knots = skin_knots(ts, ps, d_start, d_end)?;
    let ends = matrix_ends(d_start, d_end);
    let net = fields_net(cur, [&start, &end], ps, ns, ts, ends, &knots)?;
    let mut s = Surface::new(net, ps, pc, knots, uc)?;
    if es > 0.0 {
        s = remove_knots_constrained(&s, None, None, es, Direction::U)?;
    }
    if dir == Direction::V {
        s.swap_uv();
    }
    s.weights_are_valid()?;
    Ok(s)
}

/// The control net of [`skin_through_fields`] (rows across the sections): each column of the
/// sections' control points interpolated at `ts` with its end derivatives, degree `ps`, on
/// `knots`, `ns + 1` points.
fn fields_net(
    cur: &[Curve],
    [start, end]: [&Option<Vec<CPoint>>; 2],
    ps: usize,
    ns: usize,
    ts: &[f64],
    ends: MatrixEnds,
    knots: &[f64],
) -> Result<Vec<Vec<CPoint>>> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
    let nc = cur.first().map_or(0, Curve::n);
    let kv = KnotVector::from_slice(knots)?;
    let cm = calc_matrix(&kv, ps, ts, ends)?;
    let at = |f: &Option<Vec<CPoint>>, j: usize| f.as_ref().and_then(|f| f.get(j)).copied();
    let mut net: Vec<Vec<CPoint>> = vec![Vec::new(); ns + 1];
    for j in 0..=nc {
        let qw: Vec<CPoint> = cur
            .iter()
            .map(|c| c.cpts().get(j).copied())
            .collect::<Option<_>>()
            .ok_or_else(|| bad("the sections are not compatible"))?;
        let (ds, de) = (at(start, j), at(end, j));
        if ds.is_none() && de.is_none() {
            return Err(bad("one end derivative for each control point"));
        }
        let column = skin_column(&qw, ps, &kv, ds, de, &cm)?;
        if column.len() != ns + 1 {
            return Err(bad(
                "the interpolation gave another number of control points",
            ));
        }
        for (row, p) in net.iter_mut().zip(column) {
            row.push(p);
        }
    }
    Ok(net)
}

/// The skin through the cross sections `cur[0..=k]` that leaves `cur[0]` as `ends[0]` says
/// and arrives at `cur[k]` as `ends[1]` says (`None`: that end is free), of degree `deg` across
/// the sections where they and the end conditions allow it (lower for fewer conditions than
/// `deg + 1`). `es` above 0 removes knots across the sections within that tolerance, as the
/// skin without end conditions does; 0 interpolates.
///
/// The sections are made compatible in place (and `maps`, one per section when given, composed
/// with where each section's knots went). `params` are the sections' skinning parameters,
/// increasing from 0 to 1; `None` takes the chord-length parameters of the compatible control
/// points, as the skin without end conditions does (as before #33625 with
/// `homogeneous_spacing`). With [`Direction::U`] the sections are
/// v-curves (skinning in u), with [`Direction::V`] u-curves.
///
/// # Errors
///
/// `InvalidInput` for fewer than two sections, no end condition at all, [`Direction::UV`], a
/// direction that is not finite or has no length, a weight that is not finite and above 0,
/// `params` of another length than the sections, and two end sections with no parameter step
/// between them; the errors of the compatibility, parametrisation and skinning routines.
pub(crate) fn skin_with_end_tangents(
    cur: &mut [Curve],
    ends: [Option<EndTangent>; 2],
    deg: usize,
    es: f64,
    dir: Direction,
    params: Option<&[f64]>,
    homogeneous_spacing: bool,
    maps: Option<&mut [Option<KnotMap>]>,
) -> Result<Surface> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
    if cur.len() < 2 {
        return Err(bad("a skin with an end condition needs two sections"));
    }
    if dir == Direction::UV {
        return Err(bad("the skinning direction is u or v"));
    }
    if ends.iter().all(Option::is_none) {
        return Err(bad("no end condition"));
    }
    let orders = ends.map(|e| e.map_or(0, |e| e.order));
    let asked = AskedTangents::of(ends)?;
    let (mut riders, rider_of) = asked.riders(cur)?;
    let ts = prepared(cur, params, maps, &mut riders, false, homogeneous_spacing)?;
    let fields = asked.fields(cur, &riders, rider_of, &ts)?;
    // A tangent alone at each end is the skin as it always was; a higher order fixes the
    // derivatives past the first too.
    if orders.iter().all(|o| *o <= 1) {
        return skin_through_fields(cur, fields, deg, es, dir, &ts);
    }
    let ([f0, f1], [o0, o1]) = (fields, orders);
    skin_through_hermite(
        cur,
        [f0.map(|f| (f, o0)), f1.map(|f| (f, o1))],
        es,
        dir,
        &ts,
    )
}

/// The end tangents a skin is asked for, checked: of each its unit direction, weight, draft and
/// whether the speeds are measured between control points.
pub(super) struct AskedTangents([Option<(Vec3, f64, f64, bool)>; 2]);

impl AskedTangents {
    /// `ends`, checked.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a weight, an order, a draft or a direction no end can have.
    pub(super) fn of(ends: [Option<EndTangent>; 2]) -> Result<Self> {
        let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
        let leave = |e: Option<EndTangent>| -> Result<Option<(Vec3, f64, f64, bool)>> {
            let Some(e) = e else { return Ok(None) };
            // (written to accept: a NaN weight or direction fails the comparison)
            if !(e.weight > 0.0 && e.weight.is_finite()) {
                return Err(bad("an end condition's weight is a number above 0"));
            }
            if !(1..=SQUARE_MOST_ORDER).contains(&e.order) {
                return Err(bad("an end condition fixes 1 to 3 derivatives"));
            }
            if e.angle.is_nan() || e.angle.abs() > DRAFT_MOST_ANGLE {
                return Err(bad(
                    "an end condition's draft is a number within 85 degrees",
                ));
            }
            let unit = e
                .direction
                .unitize()
                .ok()
                .filter(|u| u.x.is_finite() && u.y.is_finite() && u.z.is_finite())
                .ok_or_else(|| bad("an end condition's direction has no length"))?;
            Ok(Some((unit, e.weight, e.angle, e.by_control_points)))
        };
        let [start, end] = ends;
        Ok(Self([leave(start)?, leave(end)?]))
    }

    /// A drafted end's directions, one per control point of its section as given (its unit
    /// field: the section moved by them), to be made compatible with the sections `cur`, and
    /// which of them is which end's.
    ///
    /// # Errors
    ///
    /// Those of [`drafted_rider`].
    pub(super) fn riders(&self, cur: &[Curve]) -> Result<(Vec<Curve>, [Option<usize>; 2])> {
        let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
        let (k, [start, end]) = (cur.len().saturating_sub(1), self.0);
        let mut riders = Vec::new();
        let mut rider_of = [None, None];
        for (slot, (e, at, toward)) in rider_of.iter_mut().zip([(start, 0, 1.0), (end, k, -1.0)]) {
            if let Some((unit, _, angle, _)) = e.filter(|(_, _, a, _)| *a != 0.0) {
                let section = cur.get(at).ok_or_else(|| bad("an end section"))?;
                *slot = Some(riders.len());
                riders.push(drafted_rider(section, unit, angle * toward)?);
            }
        }
        Ok((riders, rider_of))
    }

    /// The homogeneous derivative across each end section that is asked for, one per control
    /// point, along the skinning parameter at both ends: `cur` the compatible sections at `ts`,
    /// `riders` and `rider_of` from [`Self::riders`], made compatible with them.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for sections that are not compatible, without a step between them, or a
    /// derivative that is not finite; those of the curves' evaluation.
    pub(super) fn fields(
        &self,
        cur: &[Curve],
        riders: &[Curve],
        rider_of: [Option<usize>; 2],
        ts: &[f64],
    ) -> Result<[Option<Vec<CPoint>>; 2]> {
        let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
        let k = cur
            .len()
            .checked_sub(1)
            .filter(|k| *k >= 1)
            .ok_or_else(|| bad("a skin with an end condition needs two sections"))?;
        let [start, end] = self.0;
        // The derivative field of an end: each control point's own derivative, homogeneous (the
        // section's point moved by it, less the point: the weight does not change across the end).
        let field = |at: usize,
                     beside: usize,
                     (unit, weight, _, by_control_points): (Vec3, f64, f64, bool),
                     last: bool,
                     rider: Option<usize>| {
            let section = cur.get(at).ok_or_else(|| bad("an end section"))?;
            let neighbour = cur.get(beside).ok_or_else(|| bad("an end section"))?;
            let (ta, tb) = match (ts.get(at), ts.get(beside)) {
                (Some(a), Some(b)) => (*a, *b),
                _ => return Err(bad("an end section's parameter")),
            };
            let dt = (tb - ta).abs();
            if !(dt > 0.0 && dt.is_finite()) {
                return Err(bad("no parameter step between an end section and the next"));
            }
            if neighbour.cpts().len() != section.cpts().len() {
                return Err(bad("the sections are not compatible"));
            }
            if let Some(r) = rider {
                // A drafted end: one length for the section, the weight times the mean speed of
                // its rows, along each point's drafted direction (the rider less the section).
                let rider = riders.get(r).ok_or_else(|| bad("an end section"))?;
                if rider.cpts().len() != section.cpts().len() {
                    return Err(bad("the sections are not compatible"));
                }
                let mut sum = 0.0;
                for (p, q) in section.cpts().iter().zip(neighbour.cpts()) {
                    sum += dist_pt_pt(p.to_euclid(), q.to_euclid());
                }
                #[allow(clippy::cast_precision_loss)] // a section's control points
                let length = weight * sum / (dt * section.cpts().len() as f64);
                if !(length > 0.0 && length.is_finite()) {
                    return Err(bad("an end derivative that is not a finite number"));
                }
                let mut out = Vec::new();
                for (p, m) in section.cpts().iter().zip(rider.cpts()) {
                    let d = CPoint::diff(*m, *p).scale(length);
                    if ![d.x, d.y, d.z].iter().all(|c| c.is_finite()) {
                        return Err(bad("an end derivative that is not a finite number"));
                    }
                    // (the weight does not change across the end)
                    out.push(CPoint::new(
                        d.x,
                        d.y,
                        d.z,
                        if p.w == NOW { NOW } else { 0.0 },
                    ));
                }
                return Ok(out);
            }
            let speeds = end_speeds(section, neighbour, dt, by_control_points)?;
            let mut out = Vec::new();
            for (p, speed) in section.cpts().iter().zip(speeds) {
                // (a finite weight over a tiny step, or a point near the largest coordinate, can
                // still overflow: refused, never carried into the field)
                let length = weight * speed;
                if !length.is_finite() {
                    return Err(bad("an end derivative that is not a finite number"));
                }
                let d = unit * length;
                // The first section's derivative runs from the point moved back by it to the
                // point, the last section's from the point to the point moved on.
                let (from, to) = if last {
                    (*p, p.translate(d))
                } else {
                    (p.translate(-d), *p)
                };
                let moved = if last { to } else { from };
                if ![moved.x, moved.y, moved.z, moved.w]
                    .iter()
                    .all(|c| c.is_finite())
                {
                    return Err(bad("an end derivative that is not a finite number"));
                }
                out.push(CPoint::diff(to, from));
            }
            Ok(out)
        };
        let [r0, r1] = rider_of;
        let f0 = start.map(|e| field(0, 1, e, false, r0)).transpose()?;
        let f1 = end.map(|e| field(k, k - 1, e, true, r1)).transpose()?;
        Ok([f0, f1])
    }
}

/// The speed each control point of the end section `section` leaves at for a weight of 1:
/// how far it is from the same control point of the compatible `neighbour`, over the step `dt`
/// of the skinning parameter between them.
///
/// Where both sections are arcs of one circle each ([`on_one_circle`]) and not
/// `by_control_points`, a control point off the curve takes the distance between the two
/// curves' points at its Greville parameter instead. An arc's end, where the curve passes
/// through the control point, takes the speeds of its two neighbours in the share it lies
/// between them ([`joint_share`]; an open section's two ends keep their own). About one axis all
/// these distances are one, the one between the arcs' ends, so the derivative's length is one
/// all round (`sum R[j] D` is `D`) and the skin is a surface of revolution. Off one axis the
/// control points of every row across the skin lie about an arc's end as the section's do, so
/// the skin has no crease there where the two sections' arcs are split alike.
///
/// # Errors
///
/// Those of the curves' evaluation.
fn end_speeds(
    section: &Curve,
    neighbour: &Curve,
    dt: f64,
    by_control_points: bool,
) -> Result<Vec<f64>> {
    let mut speeds: Vec<f64> = section
        .cpts()
        .iter()
        .zip(neighbour.cpts())
        .map(|(p, q)| dist_pt_pt(p.to_euclid(), q.to_euclid()) / dt)
        .collect();
    if by_control_points || !on_one_circle(section)? || !on_one_circle(neighbour)? {
        return Ok(speeds);
    }
    let (p, knots) = (section.degree(), section.knots());
    #[allow(clippy::cast_precision_loss)] // the degree
    let over = 1.0 / p.max(1) as f64;
    let mut joints = Vec::new();
    for (j, speed) in speeds.iter_mut().enumerate() {
        let window = knots.get(j + 1..=j + p).unwrap_or(&[]);
        if window.first() == window.last() {
            joints.push(j);
            continue;
        }
        let greville = window.iter().sum::<f64>() * over;
        let on = section.eval(greville, Side::Left)?;
        let beside = neighbour.eval(greville, Side::Left)?;
        *speed = dist_pt_pt(on, beside) / dt;
    }
    let points: Vec<Vec3> = section.cpts().iter().map(|c| c.to_euclid()).collect();
    let closed = section.is_closed();
    for j in joints {
        let Some((before, after, share)) = joint_share(&points, j, closed) else {
            continue;
        };
        let (Some(&a), Some(&b)) = (speeds.get(before), speeds.get(after)) else {
            continue;
        };
        if let Some(speed) = speeds.get_mut(j) {
            *speed = a * (1.0 - share) + b * share;
        }
    }
    Ok(speeds)
}

/// The control points before and after `points[j]`, one the curve passes through smoothly, and
/// the share of the way from the first to the second it lies at (between 0 and 1). The first
/// and last control points of a `closed` curve are one point. `None` at an open curve's ends and
/// where the point does not lie between the two.
fn joint_share(points: &[Vec3], j: usize, closed: bool) -> Option<(usize, usize, f64)> {
    let last = points.len().checked_sub(1)?;
    if !closed && (j == 0 || j == last) {
        return None;
    }
    let own = if j == 0 { last } else { j };
    let before = own.checked_sub(1)?;
    let after = if j == last { 1 } else { j + 1 };
    let (a, at, b) = (*points.get(before)?, *points.get(j)?, *points.get(after)?);
    let way = b - a;
    let share = (at - a).dot(way) / way.dot(way);
    (share > 0.0 && share < 1.0).then_some((before, after, share))
}

/// Whether `c` runs on one circle all along, an arc of it or the whole, within `MODEL_TOL`.
/// Along a span of degree `p` the distance from the centre is that of a circle's points where a
/// polynomial of degree `2 p` vanishes, so `2 p + 1` points of the span on the circle put the
/// whole span on it.
fn on_one_circle(c: &Curve) -> Result<bool> {
    // (a polynomial curve is no circle)
    if !c.is_rational() {
        return Ok(false);
    }
    let p = c.degree();
    let steps = 2 * p.max(1);
    let mut points = Vec::new();
    for pair in c.knots().get(p..=c.cpts().len()).unwrap_or(&[]).windows(2) {
        let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        if a < b {
            for i in 0..=steps {
                #[allow(clippy::cast_precision_loss)] // twice the degree at most
                let t = i as f64 / steps as f64;
                points.push(c.eval(a + (b - a) * t, Side::Left)?);
            }
        }
    }
    let third = points.len() / 3;
    let (Some(&a), Some(&b), Some(&d)) = (points.first(), points.get(third), points.get(2 * third))
    else {
        return Ok(false);
    };
    let Some((centre, axis)) = circle_through(a, b, d) else {
        return Ok(false);
    };
    let Ok(axis) = axis.unitize() else {
        return Ok(false);
    };
    let radius = (a - centre).length();
    Ok(radius > MODEL_TOL
        && radius.is_finite()
        && points.iter().all(|q| {
            let r = *q - centre;
            (r.length() - radius).abs() <= MODEL_TOL && r.dot(axis).abs() <= MODEL_TOL
        }))
}

/// The knots across the sections of [`skin_through_hermite`]: degree `p`, the parameters `ts`
/// (`ts[0..=k]`, increasing) with `ts[0]` taking `rs` derivatives and `ts[k]` taking `re`. The
/// parameters with each end repeated once per derivative, `s[0..=n]` for `n = k + rs + re`,
/// are averaged `p` at a time for the interior knots, `u[j + p] = (s[j] + ... + s[j + p - 1]) /
/// p` for `j = 1..=n - p`, between `p + 1` knots at each end (The NURBS Book, 9.2.2, with
/// repeated parameters). With at most `p - 1` derivatives at an end, no interior knot falls on
/// an end, and two interior knots are equal only where `p + 1` parameters in a row are: none,
/// for increasing `ts`.
///
/// # Errors
///
/// `InvalidInput` for fewer than two parameters, a degree below 1, an end with `p` or more
/// derivatives, and parameters that do not increase or are not finite.
pub(crate) fn hermite_knots(ts: &[f64], p: usize, rs: usize, re: usize) -> Result<Vec<f64>> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP_HERMITE, reason);
    let (Some(&t0), Some(&tk)) = (ts.first(), ts.last()) else {
        return Err(bad("two sections' parameters"));
    };
    if ts.len() < 2 || p == 0 || rs >= p || re >= p {
        return Err(bad("an end takes fewer derivatives than the degree"));
    }
    if !ts
        .windows(2)
        .all(|w| matches!(w, [a, b] if a < b && b.is_finite()))
        || !t0.is_finite()
    {
        return Err(bad("the sections' parameters increase"));
    }
    let interior = ts.get(1..ts.len() - 1).unwrap_or(&[]);
    let s: Vec<f64> = std::iter::repeat_n(t0, rs + 1)
        .chain(interior.iter().copied())
        .chain(std::iter::repeat_n(tk, re + 1))
        .collect();
    let n = s.len() - 1;
    let mut knots: Vec<f64> = vec![t0; p + 1];
    #[allow(clippy::cast_precision_loss)] // the degree is at most 4
    let over = 1.0 / p as f64;
    for j in 1..=n.saturating_sub(p) {
        let sum: f64 = s.get(j..j + p).map_or(f64::NAN, |w| w.iter().sum());
        knots.push(sum * over);
    }
    knots.extend(std::iter::repeat_n(tk, p + 1));
    Ok(knots)
}

const OP_HERMITE: &str = "sweep::skin_ends::skin_through_hermite";

/// The skin through the compatible sections `cur[0..=k]` at the parameters `ts` whose ends fix
/// more than a tangent: `fields[0]` at `cur[0]`, `fields[1]` at `cur[k]` (`None`: that end is
/// free), each the first derivative across the section per control point (homogeneous, as
/// [`skin_through_fields`] takes it) and the number of derivatives fixed, 1 to
/// [`SQUARE_MOST_ORDER`]; the derivatives past the first are 0. Each column of control points
/// is the B-spline Hermite interpolant of degree `max(3, most order + 1)` on [`hermite_knots`]:
/// its points at `ts` and those derivatives, one square system for every column (the
/// basis and its derivatives at the parameters), solved once with pivoting. `es` and `dir` as
/// [`skin_through_fields`] takes them.
///
/// # Errors
///
/// `InvalidInput` for fewer than two sections, sections that are not compatible, a field of
/// another length than the section's control points, an order outside 1 to
/// [`SQUARE_MOST_ORDER`] or no end condition; a singular system and the errors of the basis,
/// the surface and the weights' check.
fn skin_through_hermite(
    cur: &[Curve],
    fields: [Option<(Vec<CPoint>, usize)>; 2],
    es: f64,
    dir: Direction,
    ts: &[f64],
) -> Result<Surface> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP_HERMITE, reason);
    let k = cur
        .len()
        .checked_sub(1)
        .filter(|k| *k >= 1)
        .ok_or_else(|| bad("a skin with an end condition needs two sections"))?;
    let first = cur.first().ok_or_else(|| bad("an end section"))?;
    let (nc, pc, uc) = (first.n(), first.degree(), first.knots().to_vec());
    if cur.iter().any(|c| c.n() != nc) || ts.len() != k + 1 {
        return Err(bad("the sections are not compatible"));
    }
    for c in cur {
        if c.is_rational() {
            c.weights_are_valid()?;
        }
    }
    // (made rational all or none by `prepared`)
    let rational = first.is_rational();
    let [start, end] = fields;
    let order = |f: &Option<(Vec<CPoint>, usize)>| -> Result<usize> {
        match f {
            None => Ok(0),
            Some((f, o)) if f.len() == nc + 1 && (1..=SQUARE_MOST_ORDER).contains(o) => Ok(*o),
            Some(_) => Err(bad(
                "one end derivative for each control point, and 1 to 3 derivatives",
            )),
        }
    };
    let (rs, re) = (order(&start)?, order(&end)?);
    if rs + re == 0 {
        return Err(bad("no end condition"));
    }
    let p = (rs.max(re) + 1).max(3);
    let n = k + rs + re;
    let knots = hermite_knots(ts, p, rs, re)?;
    let kv = KnotVector::from_slice(&knots)?;
    let (t0, tk) = (
        ts.first().copied().unwrap_or(0.0),
        ts.last().copied().unwrap_or(1.0),
    );
    // The rows: the first section, its derivatives, the sections between, the last section's
    // derivatives, the last section; each the basis (or its derivative) at its parameter.
    let mut rows: Vec<(f64, Side, usize)> = vec![(t0, Side::Right, 0)];
    rows.extend((1..=rs).map(|d| (t0, Side::Right, d)));
    rows.extend(
        ts.get(1..k)
            .unwrap_or(&[])
            .iter()
            .map(|t| (*t, Side::Right, 0)),
    );
    rows.extend((1..=re).map(|d| (tk, Side::Left, d)));
    rows.push((tk, Side::Left, 0));
    if rows.len() != n + 1 {
        return Err(bad("the sections are not compatible"));
    }
    let mut m = RealMatrix::new(n, n, MatrixType::Full, 0)?;
    for (r, (t, side, d)) in rows.iter().enumerate() {
        for j in 0..=n {
            let ders = kv.basis_i_derivs(j, p, *t, *side, *d)?;
            let v = ders.get(*d).copied().unwrap_or(0.0);
            if v != 0.0 {
                m.set(r, j, v)?;
            }
        }
    }
    let pivots = m.lu_decompose_pivot()?;
    // The right-hand side of row `r` for column `j`: a point, the first derivative, or 0.
    let rhs = |r: usize, j: usize| -> Option<CPoint> {
        let (_, _, d) = rows.get(r)?;
        let field =
            |f: &Option<(Vec<CPoint>, usize)>| f.as_ref().and_then(|(f, _)| f.get(j)).copied();
        match (r, *d) {
            (_, 0) => {
                // The sections in order: row 0, then the interior rows after the start's
                // derivatives, then the last row.
                let i = if r == 0 {
                    0
                } else if r == n {
                    k
                } else {
                    r - rs
                };
                cur.get(i).and_then(|c| c.cpts().get(j)).copied()
            }
            (r, 1) if r <= rs => field(&start),
            (_, 1) => field(&end),
            _ => Some(CPoint::new(0.0, 0.0, 0.0, 0.0)),
        }
    };
    let mut net: Vec<Vec<CPoint>> = (0..=n).map(|_| Vec::new()).collect();
    for j in 0..=nc {
        let b: Vec<CPoint> = (0..=n)
            .map(|r| rhs(r, j))
            .collect::<Option<_>>()
            .ok_or_else(|| bad("the sections are not compatible"))?;
        // Homogeneous coordinates; non-rational sections carry no weight (`NOW`), which stays.
        let mut coords = [
            b.iter().map(|q| q.x).collect::<Vec<f64>>(),
            b.iter().map(|q| q.y).collect(),
            b.iter().map(|q| q.z).collect(),
            b.iter().map(|q| q.w).collect(),
        ];
        let solved = if rational { 4 } else { 3 };
        for c in coords.iter_mut().take(solved) {
            m.for_back_pivot(&pivots, c)?;
        }
        let [x, y, z, w] = &coords;
        for (i, row) in net.iter_mut().enumerate() {
            let w = if rational {
                w.get(i).copied()
            } else {
                Some(NOW)
            };
            match (x.get(i), y.get(i), z.get(i), w) {
                (Some(x), Some(y), Some(z), Some(w)) => row.push(CPoint::new(*x, *y, *z, w)),
                _ => {
                    return Err(bad(
                        "the interpolation gave another number of control points",
                    ))
                }
            }
        }
    }
    if net
        .iter()
        .flatten()
        .any(|q| ![q.x, q.y, q.z].iter().all(|c| c.is_finite()) || (rational && !q.w.is_finite()))
    {
        return Err(bad("an end derivative that is not a finite number"));
    }
    let mut s = Surface::new(net, p, pc, knots, uc)?;
    if es > 0.0 {
        s = remove_knots_constrained(&s, None, None, es, Direction::U)?;
    }
    if dir == Direction::V {
        s.swap_uv();
    }
    s.weights_are_valid()?;
    Ok(s)
}

const OP_LEAVE: &str = "sweep::skin_ends::skin_leaving";

/// The skin through the cross sections `cur[0..=k]` (v-curves, skinned in u) that leaves
/// `cur[0]` and arrives at `cur[k]` as `leaves` say, measured against `natural`, today's skin
/// through them with no end condition (made at the parameters `params`, or chord-length ones
/// when `None`): cubic across the sections on the knots `knot_vector_end_derivs(ts, 3)` at
/// today's parameters `ts`, with both ends conditioned.
///
/// An end's field is today's derivative across the section (`D0`, the difference of the first
/// or last two control rows of `natural` in homogeneous space over its knot step, one per
/// control point of the compatible section) turned and scaled per control point. With `L` a
/// control point's Euclidean leaving derivative (into the loft, `(l_xyz - P l_w) / w`), `n` the
/// section plane's normal towards the loft, `T` the section's unit tangent (at the control
/// point's Greville parameter) and `N` its outward normal in the plane (from the winding for a
/// closed section, `T × n` for an open one), the turned derivative is
/// `(L·T) T + (α cos a + H sin a) N + (H cos a - α sin a) n` for `α = L·N`, `H = L·n`; at a
/// corner (two pieces meeting there with tangents `runs::smooth` does not join) it is
/// `h n + q`, `h` the mean of the two pieces' turned heights `h_i = H cos a - α_i sin a` and
/// `q` in the plane with `q·N_i = h (α_i cos a + H sin a) / h_i`: both walls' tangent planes
/// there turn by exactly `a`. The homogeneous derivative is `w L' + P l_w` with `l_w` kept, then
/// scaled by the strength. Exact on straight pieces with corners alike on either side.
///
/// On a rational section a control point off the curve does not take the unit normal `N`: it
/// takes the control vector `M` of the normal at it (for an arc `(P - C) / r`, `C` the centre
/// and `r` the radius: longer than 1 between two quarters' ends), and `α` is read along `M`
/// (`α = L·M / M·M`, the change `α (cos a - 1) M + H sin a M` in the plane). On arcs about one
/// axis with one `α` and `H` the turned field is then the turned direction at every point of
/// the section, so the skin between coaxial circles is a surface of revolution. At a smooth
/// joint of a rational section the joint's change is the one its two neighbours' changes make
/// there (the joint's own for coaxial circles), so the skin stays tangent-continuous across
/// the joint where today's is; for other sections the turn at the joint is then near `a`, not
/// exactly `a`.
///
/// At angle 0 and strength 1 on both ends the skin is `natural` to rounding: today's skin lies
/// in the space of the conditioned one (its knots are among these, Schoenberg-Whitney holds) and
/// meets the same conditions, and the interpolant is unique.
///
/// # Errors
///
/// [`SweepFailure::LoftEndStrength`] for a strength that is not a number above 0 and below
/// [`LEAVE_STRENGTH_BELOW`], [`SweepFailure::LoftEndAngle`] for an angle that is not a number
/// within [`LEAVE_MOST_ANGLE`], [`SweepFailure::LoftEndAngleOffPlane`] for an angle at a
/// section whose control points do not lie in a plane (within `MODEL_TOL`), and
/// [`SweepFailure::LoftEndTurnedFlat`] where today's skin leaves along the section's plane or
/// a turned corner direction would; `PortInvariant` for a `natural` that is not a skin through
/// the compatible sections; those of the compatibility, parametrisation and interpolation.
pub(crate) fn skin_leaving(
    cur: &mut [Curve],
    natural: &Surface,
    leaves: [Leave; 2],
    es: f64,
    params: Option<&[f64]>,
    homogeneous_spacing: bool,
    maps: Option<&mut [Option<KnotMap>]>,
) -> Result<Surface> {
    for (end, l) in leaves.iter().enumerate() {
        if !(l.strength > 0.0 && l.strength < LEAVE_STRENGTH_BELOW) {
            return Err(SolidError::sweep(
                OP_LEAVE,
                SweepFailure::LoftEndStrength {
                    end,
                    strength: l.strength,
                },
            ));
        }
        // (not a number refused too)
        if l.angle.is_nan() || l.angle.abs() > LEAVE_MOST_ANGLE {
            return Err(SolidError::sweep(
                OP_LEAVE,
                SweepFailure::LoftEndAngle {
                    end,
                    angle: l.angle,
                },
            ));
        }
    }
    if cur.len() < 2 {
        return Err(SolidError::invalid_input(
            OP_LEAVE,
            "a loft end needs two sections",
        ));
    }
    let ts = prepared(
        cur,
        params,
        maps,
        &mut Vec::new(),
        false,
        homogeneous_spacing,
    )?;
    let fields = leave_fields(cur, natural, leaves)?.map(Some);
    skin_through_fields(cur, fields, 3, es, Direction::U, &ts)
}

/// The derivatives of `natural`, a skin through the compatible sections `cur`, across its first and
/// its last section (homogeneous, along u), turned and scaled as `leaves` ask ([`skin_leaving`]).
///
/// # Errors
///
/// As [`skin_leaving`]'s for a section off its plane, a direction turned flat and a `natural` that
/// is not such a skin.
pub(super) fn leave_fields(
    cur: &[Curve],
    natural: &Surface,
    leaves: [Leave; 2],
) -> Result<[Vec<CPoint>; 2]> {
    let k = cur
        .len()
        .checked_sub(1)
        .filter(|k| *k >= 1)
        .ok_or_else(|| SolidError::invalid_input(OP_LEAVE, "a loft end needs two sections"))?;
    let not_today = || SolidError::PortInvariant {
        operation: OP_LEAVE,
        reason: "today's skin is a skin through the compatible sections, in u",
    };
    // Today's derivatives across the first and the last section (both along increasing u).
    let mut d0: Option<Curve> = None;
    let mut d1: Option<Curve> = None;
    cross_bound_deriv_crv_non_rat_srf(natural, Boundary::Left, &mut d0)?;
    cross_bound_deriv_crv_non_rat_srf(natural, Boundary::Right, &mut d1)?;
    let mut fields = [Vec::new(), Vec::new()];
    for (end, (derivative, at)) in [(d0, 0), (d1, k)].into_iter().enumerate() {
        let derivative = derivative.ok_or_else(not_today)?;
        let section = cur.get(at).ok_or_else(not_today)?;
        if derivative.cpts().len() != section.cpts().len()
            || derivative.degree() != section.degree()
        {
            return Err(not_today());
        }
        let leave = leaves.get(end).copied().unwrap_or_default();
        // Into the loft at both ends: the last section's derivative points out of it.
        let sign = if end == 0 { 1.0 } else { -1.0 };
        let into: Vec<CPoint> = derivative.cpts().iter().map(|d| d.scale(sign)).collect();
        let turned = if leave.angle == 0.0 {
            into
        } else {
            turned_field(section, &into, leave.angle, end)?
        };
        let out: Vec<CPoint> = turned
            .iter()
            .map(|d| d.scale(leave.strength * sign))
            .collect();
        if let Some(slot) = fields.get_mut(end) {
            *slot = out;
        }
    }
    Ok(fields)
}

/// The conditioned skin `skin` ([`skin_leaving`]) proved regular: its reduced normal does not
/// vanish on any of its Bezier patches, so it neither folds to a cusp nor turns over
/// (`offset::construction::sheets::certify_regular` at distance 0, whose forms are then the
/// squared normal; a bounded number of patches, the kernel's cancel polled). Today's skin is
/// never checked: only a skin a non-default leave made.
///
/// # Errors
///
/// [`SweepFailure::LoftEndFolds`] naming the ends whose leave is not the default where
/// regularity is not proved; `PortInvariant` for a skin with no NURB; those of the proof.
pub(crate) fn leave_regular(k: &Kernel, skin: &BSplineSurface, leaves: [Leave; 2]) -> Result<()> {
    use crate::offset::construction::sheets::{certify_regular, Regularity};
    let nurb = skin.gw_nurb().ok_or(SolidError::PortInvariant {
        operation: OP_LEAVE,
        reason: "a skin made from its NURB has one",
    })?;
    if certify_regular(k, nurb, 0.0, None)? == Regularity::Regular {
        return Ok(());
    }
    let [first, last] = leaves.map(|l| !l.is_default());
    Err(SolidError::sweep(
        OP_LEAVE,
        SweepFailure::LoftEndFolds { first, last },
    ))
}

/// The unit tangent of `c` at `u`, from the span `side` says.
fn unit_tangent(c: &Curve, u: f64, side: Side) -> Option<Vec3> {
    let d = c.derivs(u, side, 1).ok()?;
    let t = *d.get(1)?;
    t.unitize()
        .ok()
        .filter(|t| t.x.is_finite() && t.y.is_finite() && t.z.is_finite())
}

/// Twice the area the closed curve `c` sweeps about `n` (positive counter-clockwise), span by
/// span ([`span_swept`]) over its knot spans, from exact evaluations.
fn winding(c: &Curve, n: Vec3) -> Option<f64> {
    let origin = c.cpts().first()?.to_euclid();
    let mut area = 0.0;
    for pair in c.knots().windows(2) {
        let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        if a.is_nan() || b.is_nan() || b <= a {
            continue;
        }
        area += span_swept(origin, n, a, b, |t| {
            let d = c.derivs(t, Side::Left, 1).ok()?;
            Some((*d.first()?, *d.get(1)?))
        })?;
    }
    area.is_finite().then_some(area)
}

/// Twice the area a curve sweeps about `n`, seen from `origin`, over its span from `a` to `b`
/// (`∫ (p - origin) × p' · n`), from `at`, the curve's point and first derivative at a
/// parameter: the triangle from `origin` over the span's chord, exact, plus the span's bulge
/// from its chord, `∫ (p - p(a)) × p' · n`, by the eight-point Gauss rule. On a straight span
/// the bulge is 0 at every point however the parameter runs (a rational span of very uneven
/// weights), so the sum of a closed loop's spans is the exact polygon through its knot points
/// plus the bulges of its curved spans alone.
pub fn span_swept(
    origin: Vec3,
    n: Vec3,
    a: f64,
    b: f64,
    at: impl Fn(f64) -> Option<(Vec3, Vec3)>,
) -> Option<f64> {
    let (start, _) = at(a)?;
    let (end, _) = at(b)?;
    let (mid, half) = (0.5 * (a + b), 0.5 * (b - a));
    let mut bulge = 0.0;
    for (x, w) in GAUSS_8 {
        let (p, dp) = at(mid + half * x)?;
        bulge += w * half * (p - start).cross(dp).dot(n);
    }
    Some((start - origin).cross(end - start).dot(n) + bulge)
}

/// The control vector of the section's unit normal at the control point `at` off the curve:
/// `N + κ (at - X)`, `X` the curve's point at the control point's Greville parameter `u`, `N`
/// the unit normal `outward` there and `κ` the curvature (positive where the curve turns away
/// from `N`), in the plane of normal `n`. On an arc this is `(at - C) / r` from its centre `C`
/// and radius `r`, on a straight piece `N`; on another curve, that of the circle which
/// osculates it at `X`.
fn normal_control(section: &Curve, u: f64, at: Vec3, outward: Vec3, n: Vec3) -> Option<Vec3> {
    let d = section.derivs(u, Side::Left, 2).ok()?;
    let (x, d1, d2) = (*d.first()?, *d.get(1)?, *d.get(2)?);
    let curvature = -d2.dot(outward) / d1.dot(d1);
    let m = outward + (at - x) * curvature;
    let m = m - n * m.dot(n);
    let size = m.dot(m);
    (size > 0.0 && size.is_finite()).then_some(m)
}

/// Gives each smooth joint in `joints` the change (turned less today's, `turns` holding today's
/// and the turned derivative per control point) that its two neighbours' changes make there: a
/// joint at the share `s` of the way from one neighbour to the other takes `1 - s` of the first
/// change and `s` of the second. The same relation holds between the control points, weights
/// included, so the turn adds no crease across the joint. The first and last control points of
/// a closed section are one joint.
///
/// From degree 2 on, no joint reads a change that another joint here has set. A joint `j` has its
/// `p` knots `j + 1 ..= j + p` equal, so two joints side by side would share a knot and need one of
/// multiplicity `p + 1`, which no valid knot vector has inside. Both ends of a closed section read
/// the same two neighbours, which are not joints either. At degree 1 every control point is one:
/// on a polyline of unequal weights (equal ones never come here), a joint in a straight run reads
/// the change already set at the joint before it.
fn join_turns(turns: &mut [(Vec3, Vec3)], joints: &[usize], points: &[Vec3]) {
    let last = points.len().saturating_sub(1);
    for &j in joints {
        let prev = if j == 0 {
            last.saturating_sub(1)
        } else {
            j - 1
        };
        let next = if j == last { 1 } else { j + 1 };
        let (Some(&a), Some(&p), Some(&b)) = (points.get(prev), points.get(j), points.get(next))
        else {
            continue;
        };
        let chord = b - a;
        let share = (p - a).dot(chord) / chord.dot(chord);
        if !(share > 0.0 && share < 1.0) {
            continue;
        }
        let change = |i: usize| turns.get(i).map(|(today, turned)| *turned - *today);
        let (Some(from), Some(to)) = (change(prev), change(next)) else {
            continue;
        };
        if let Some((today, turned)) = turns.get_mut(j) {
            *turned = *today + from * (1.0 - share) + to * share;
        }
    }
}

/// The leaving derivatives `field` (homogeneous, one per control point of `section`, into the
/// loft) turned by `angle` about the section's tangent ([`skin_leaving`]'s rule), for the end
/// `end` (0 the first, 1 the last).
fn turned_field(section: &Curve, field: &[CPoint], angle: f64, end: usize) -> Result<Vec<CPoint>> {
    let off = || SolidError::sweep(OP_LEAVE, SweepFailure::LoftEndAngleOffPlane { end });
    let flat = || SolidError::sweep(OP_LEAVE, SweepFailure::LoftEndTurnedFlat { end });
    let cpts = section.cpts();
    if cpts.len() != field.len() {
        return Err(SolidError::invalid_input(
            OP_LEAVE,
            "one end derivative for each control point of the section",
        ));
    }
    // A control point's Euclidean point and weight (1 for a non-rational one).
    let point = |p: &CPoint| (p.to_euclid(), if p.w == NOW { 1.0 } else { p.w });
    let euclid = |l: &CPoint, p: &CPoint| -> Vec3 {
        let (at, w) = point(p);
        let l3 = Vec3::new(l.x, l.y, l.z);
        if l.w == NOW {
            l3
        } else {
            (l3 - at * l.w) * (1.0 / w)
        }
    };
    let points: Vec<Vec3> = cpts.iter().map(|p| point(p).0).collect();
    let leaves: Vec<Vec3> = field.iter().zip(cpts).map(|(l, p)| euclid(l, p)).collect();
    let frame = AngleFrame::of(&points, &leaves, section.is_closed(), |n| {
        winding(section, n)
    })
    .map_err(|e| match e {
        FrameFailure::OffPlane => off(),
        FrameFailure::Flat => flat(),
    })?;
    let n = frame.n;
    let outward = |t: Vec3| frame.outward(t);
    let in_plane = |t: Vec3| (t - n * t.dot(n)).unitize().ok();
    let (cos, sin) = (det::cos(angle), det::sin(angle));
    let inside = |l: Vec3, t: Vec3| {
        let nn = outward(t);
        let (al, h) = (l.dot(nn), l.dot(n));
        t * l.dot(t) + nn * (al * cos + h * sin) + n * (h * cos - al * sin)
    };
    let p = section.degree();
    let knots = section.knots();
    let (Some(&u_min), Some(&u_max)) = (knots.first(), knots.last()) else {
        return Err(off());
    };
    let last = cpts.len().saturating_sub(1);
    let closed = section.is_closed();
    // Unequal weights: the control points off the curve take the normal's control vector.
    let weight = cpts.first().map_or(1.0, |c| point(c).1);
    let rational = cpts.iter().any(|c| (point(c).1 - weight).abs() > 0.0);
    // `inside` with the normal's control vector `m` for the unit normal.
    let along = |l: Vec3, m: Vec3| {
        let h = l.dot(n);
        let al = (l - n * h).dot(m) / m.dot(m);
        l - n * h + m * (al * (cos - 1.0) + h * sin) + n * (h * cos - al * sin)
    };
    let mut turns = Vec::new();
    let mut joints = Vec::new();
    for (j, (l, cp)) in field.iter().zip(cpts).enumerate() {
        let window = knots.get(j + 1..=j + p).ok_or_else(off)?;
        let greville = window.iter().sum::<f64>() / p.max(1) as f64;
        // A control point the curve passes through (its knot repeated the degree times) can
        // be a corner between two pieces.
        let through = window.first() == window.last();
        let (before, after) = if through {
            let before = if j == 0 {
                closed
                    .then(|| unit_tangent(section, u_max, Side::Right))
                    .flatten()
            } else {
                unit_tangent(section, greville, Side::Right)
            };
            let after = if j == last {
                closed
                    .then(|| unit_tangent(section, u_min, Side::Left))
                    .flatten()
            } else {
                unit_tangent(section, greville, Side::Left)
            };
            (before.and_then(in_plane), after.and_then(in_plane))
        } else {
            let t = unit_tangent(section, greville, Side::Left).and_then(in_plane);
            (t, t)
        };
        let ll = euclid(l, cp);
        if rational && through && matches!((before, after), (Some(a), Some(b)) if smooth(a, b)) {
            joints.push(j);
        }
        let turned = match (before, after) {
            (Some(a), Some(b)) if !smooth(a, b) => {
                let (n1, n2) = (outward(a), outward(b));
                let m = n.cross(n1);
                let across = m.dot(n2);
                if across.abs() < 1e-9 {
                    // Pieces that turn back on each other: no plane meets both.
                    inside(ll, b)
                } else {
                    let h = ll.dot(n);
                    let (a1, a2) = (ll.dot(n1), ll.dot(n2));
                    let (h1, h2) = (h * cos - a1 * sin, h * cos - a2 * sin);
                    let same_side = h1 * h2;
                    if same_side.is_nan() || same_side <= 0.0 {
                        return Err(flat());
                    }
                    let mean = 0.5 * (h1 + h2);
                    let (r1, r2) = (
                        mean * (a1 * cos + h * sin) / h1,
                        mean * (a2 * cos + h * sin) / h2,
                    );
                    let beta = (r2 - r1 * n1.dot(n2)) / across;
                    n * mean + n1 * r1 + m * beta
                }
            }
            (a, b) => {
                let t = b.or(a).ok_or_else(off)?;
                if rational && !through {
                    let m = normal_control(section, greville, point(cp).0, outward(t), n);
                    along(ll, m.ok_or_else(off)?)
                } else {
                    inside(ll, t)
                }
            }
        };
        turns.push((ll, turned));
    }
    join_turns(&mut turns, &joints, &points);
    let mut out = Vec::new();
    for ((l, cp), (_, turned)) in field.iter().zip(cpts).zip(turns) {
        // One rule for every point: the turned direction leaves into the loft.
        let height = turned.dot(n);
        if height.is_nan() || height <= 0.0 {
            return Err(flat());
        }
        let (at, w) = point(cp);
        let back = if l.w == NOW {
            CPoint::new(turned.x, turned.y, turned.z, NOW)
        } else {
            let xyz = turned * w + at * l.w;
            CPoint::new(xyz.x, xyz.y, xyz.z, l.w)
        };
        if ![back.x, back.y, back.z, back.w]
            .iter()
            .all(|c| c.is_finite() || *c == NOW)
        {
            return Err(flat());
        }
        out.push(back);
    }
    Ok(out)
}

const OP_DRAFT: &str = "sweep::skin_ends::drafted_rider";

/// One smooth piece of a drafted end's section, between two of its knots the curve passes
/// through: a line, its outward normal in the section's plane; or a circle arc, its centre,
/// radius and which way its outward normal runs (`1` away from the centre, `-1` towards it).
#[derive(Clone, Copy, Debug)]
enum DraftPiece {
    Line {
        tangent: Vec3,
        outward: Vec3,
    },
    Arc {
        centre: Vec3,
        radius: f64,
        away: f64,
    },
}

impl DraftPiece {
    /// The drafted direction at a point `p` of the piece's control polygon (not of unit length
    /// off the curve): `cos a n + sin a m(p)`, `m` the outward normal, for an arc
    /// `(p - centre) / radius` signed, which is affine in `p`.
    fn at(&self, p: Vec3, n: Vec3, (cos, sin): (f64, f64)) -> Vec3 {
        match *self {
            Self::Line { outward, .. } => n * cos + outward * sin,
            Self::Arc {
                centre,
                radius,
                away,
            } => n * cos + (p - centre) * (sin * away / radius),
        }
    }
}

/// The rider curve of a drafted end ([`SkinEnd::Drafted`]): `section` with each control
/// point `P` moved by its drafted direction `cos a n + sin a m(P)`, `n` the unit `direction`
/// the end leaves along at draft 0 and `m` the section's outward normal in its plane (outward
/// from its winding about `n`), on the section's knots and weights. The rider less the section
/// is the end's derivative field at unit length.
///
/// The field is exact on the drafted extrusion. On a line the outward normal is one vector.
/// On a circle arc about `c` of radius `r`, `W m = (X - W c) / r` (`X`, `W` the homogeneous
/// point and weight of the curve) is the same affine map of the homogeneous control points as
/// of the curve, so the field's curve, `sum N_j w_j (cos a n + sin a (P_j - c) / r)`, is
/// `W (cos a n + sin a m)` at every point of the arc: the skin leaves along the cone's rulings
/// all along it, however the arc is held. The pieces are the spans between the knots the curve
/// passes through (repeated the degree times); a control point between two pieces (its
/// Greville abscissa on that knot) takes the direction both give where they join smoothly, and
/// at a corner of two lines the line both drafted planes share, of the same height.
///
/// # Errors
///
/// `InvalidInput` for a section that is not closed or winds about nothing, a piece that is
/// neither a line nor a circle arc about `n` (within `MODEL_TOL`), a corner where a circle arc
/// meets another piece, and a corner whose drafted planes share no line that rises.
fn drafted_rider(section: &Curve, direction: Vec3, angle: f64) -> Result<Curve> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP_DRAFT, reason);
    let n = direction
        .unitize()
        .map_err(|_| bad("an end condition's direction has no length"))?;
    if !section.is_closed() {
        return Err(bad("a drafted end needs a closed section"));
    }
    let turn = winding(section, n)
        .filter(|w| *w != 0.0)
        .ok_or_else(|| bad("a drafted end needs a section that winds about its direction"))?;
    let sense = if turn > 0.0 { 1.0 } else { -1.0 };
    let p = section.degree();
    let knots = section.knots();
    let cpts = section.cpts();
    let (Some(&u0), Some(&u1)) = (knots.get(p), knots.get(cpts.len())) else {
        return Err(bad("a drafted end needs a clamped section"));
    };
    if !(u1 > u0 && u1.is_finite()) {
        return Err(bad("a drafted end needs a clamped section"));
    }
    // The knots the curve passes through: the pieces' ends.
    let mut breaks = vec![u0];
    let mut i = p + 1;
    while i < cpts.len() {
        let Some(&u) = knots.get(i) else { break };
        let repeats = knots.iter().skip(i).take_while(|k| **k == u).count();
        if repeats >= p && u > u0 && u < u1 {
            breaks.push(u);
        }
        i += repeats.max(1);
    }
    breaks.push(u1);
    let point = |u: f64| section.eval(u, Side::Left);
    let mut pieces = Vec::new();
    for pair in breaks.windows(2) {
        let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        let samples: Vec<Vec3> = (0..=8u8)
            .map(|i| point(a + (b - a) * f64::from(i) / 8.0))
            .collect::<Result<_>>()?;
        pieces.push(draft_piece(section, &samples, (a + b) * 0.5, n, sense)?);
    }
    let (cos, sin) = (det::cos(angle), det::sin(angle));
    let span = u1 - u0;
    #[allow(clippy::cast_precision_loss)] // the degree
    let over = 1.0 / p.max(1) as f64;
    let last_piece = pieces.len().saturating_sub(1);
    let mut moved = Vec::new();
    for (j, cp) in cpts.iter().enumerate() {
        let window = knots
            .get(j + 1..=j + p)
            .ok_or_else(|| bad("the section's knots"))?;
        let greville = window.iter().sum::<f64>() * over;
        let at = cp.to_euclid();
        let on_break = breaks
            .iter()
            .position(|b| (greville - b).abs() <= 1e-12 * span);
        let d = if let Some(b) = on_break {
            // (the closed curve's ends are one point between its last piece and its first)
            let before = if b == 0 { last_piece } else { b - 1 };
            let after = if b + 1 == breaks.len() { 0 } else { b };
            let (Some(pa), Some(pb)) = (pieces.get(before), pieces.get(after)) else {
                return Err(bad("the section's pieces"));
            };
            let (da, db) = (pa.at(at, n, (cos, sin)), pb.at(at, n, (cos, sin)));
            if (da - db).length() <= 1e-9 {
                da
            } else if let (
                DraftPiece::Line { tangent: ta, .. },
                DraftPiece::Line { tangent: tb, .. },
            ) = (pa, pb)
            {
                // The line both drafted planes share, risen as far as the planes' rulings.
                let e = ta.cross(da).cross(tb.cross(db));
                let h = e.dot(n);
                if !(h.abs() > 1e-9 * e.length() && h.is_finite()) {
                    return Err(bad(
                        "a corner of a drafted end whose planes share no line that rises",
                    ));
                }
                e * (cos / h)
            } else {
                return Err(bad(
                    "a drafted end turns a corner only between two lines: a circle arc there must join smoothly",
                ));
            }
        } else {
            let piece = breaks
                .windows(2)
                .position(|w| matches!(w, [a, b] if greville > *a && greville < *b))
                .and_then(|i| pieces.get(i))
                .ok_or_else(|| bad("the section's pieces"))?;
            piece.at(at, n, (cos, sin))
        };
        if !(d.x.is_finite() && d.y.is_finite() && d.z.is_finite()) {
            return Err(bad("an end derivative that is not a finite number"));
        }
        moved.push(cp.translate(d));
    }
    Curve::new(moved, p, knots.to_vec())
}

/// The piece of a drafted end's section through `samples` (its points at nine even steps of
/// its parameter, ends included), `mid` the parameter half way: a line, or a circle arc about
/// an axis along `n`, both within `MODEL_TOL`; outward from the section's winding `sense`
/// about `n`.
fn draft_piece(
    section: &Curve,
    samples: &[Vec3],
    mid: f64,
    n: Vec3,
    sense: f64,
) -> Result<DraftPiece> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP_DRAFT, reason);
    let (Some(&first), Some(&last)) = (samples.first(), samples.last()) else {
        return Err(bad("the section's pieces"));
    };
    let tangent = unit_tangent(section, mid, Side::Left)
        .ok_or_else(|| bad("a drafted end's section has no tangent"))?;
    let outward = tangent
        .cross(n)
        .unitize()
        .map_err(|_| bad("a drafted end's section runs along its direction"))?
        * sense;
    let chord = last - first;
    if let Ok(along) = chord.unitize() {
        if samples
            .iter()
            .all(|q| (*q - first).cross(along).length() <= MODEL_TOL)
        {
            return Ok(DraftPiece::Line {
                tangent: along,
                outward,
            });
        }
    }
    // A circle through three of the points, in a plane square to `n`, through all of them.
    let (Some(&a), Some(&b), Some(&c)) = (samples.get(1), samples.get(4), samples.get(7)) else {
        return Err(bad("the section's pieces"));
    };
    let not_arc = || bad("a drafted end follows only lines and circle arcs about its direction");
    let (centre, w) = circle_through(a, b, c).ok_or_else(not_arc)?;
    if w.cross(n).length() > 1e-9 * det::sqrt(w.dot(w)) {
        return Err(not_arc());
    }
    let radius = (a - centre).length();
    if !(radius > MODEL_TOL && radius.is_finite())
        || samples.iter().any(|q| {
            ((*q - centre).length() - radius).abs() > MODEL_TOL
                || (*q - centre).dot(n).abs() > MODEL_TOL
        })
    {
        return Err(not_arc());
    }
    let at = section.eval(mid, Side::Left)?;
    let away = if (at - centre).dot(outward) > 0.0 {
        1.0
    } else {
        -1.0
    };
    Ok(DraftPiece::Arc {
        centre,
        radius,
        away,
    })
}

/// The centre of the circle through three points and a normal of its plane (twice the
/// triangle's area long); `None` for points on one line.
fn circle_through(a: Vec3, b: Vec3, c: Vec3) -> Option<(Vec3, Vec3)> {
    let (u, v) = (a - c, b - c);
    let w = u.cross(v);
    let ww = w.dot(w);
    (ww > 0.0 && ww.is_finite()).then(|| {
        let centre = c + (v * u.dot(u) - u * v.dot(v)).cross(w) * (0.5 / ww);
        (centre, w)
    })
}

/// The plane through `points` (a unit normal, either way round) when they all lie within
/// `MODEL_TOL` of it: through their mean, spanned by the farthest point from it and the
/// point that turns farthest from that.
fn plane_of(points: &[Vec3]) -> Option<Vec3> {
    let n = points.len();
    if n < 3 {
        return None;
    }
    let mean = points.iter().fold(Vec3::ZERO, |a, p| a + *p) * (1.0 / n as f64);
    let far = points
        .iter()
        .map(|p| *p - mean)
        .max_by(|a, b| a.length().total_cmp(&b.length()))?;
    let normal = points
        .iter()
        .map(|p| far.cross(*p - mean))
        .max_by(|a, b| a.length().total_cmp(&b.length()))?
        .unitize()
        .ok()?;
    points
        .iter()
        .all(|p| (*p - mean).dot(normal).abs() <= MODEL_TOL)
        .then_some(normal)
}

/// Why an end section has no frame for an angle ([`AngleFrame::of`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameFailure {
    /// Its control points do not lie in one plane (within `MODEL_TOL`), or a closed section
    /// sweeps no area about its normal.
    OffPlane,
    /// Today's skin leaves along the plane, on the whole: no side towards the loft.
    Flat,
}

/// The frame an end's angle turns in, one for the build ([`turned_field`]) and the handles
/// (the end frames of `solidcore-sweep`'s `loft_end_frames`): the section plane's unit normal
/// towards the loft and the section's winding about it.
#[derive(Debug, Clone, Copy)]
pub struct AngleFrame {
    /// The plane's unit normal on the side today's skin leaves to.
    pub n: Vec3,
    /// Whether the section winds counter-clockwise about `n` (an open section counts as one).
    pub counter: bool,
}

impl AngleFrame {
    /// The frame of an end section from its control points `points` (in the plane of
    /// [`plane_of`]), today's leaving derivative at each, into the loft (`leaves`, summed for the
    /// side), whether it closes, and `winding`, twice the area it sweeps about a normal.
    ///
    /// # Errors
    ///
    /// [`FrameFailure::OffPlane`] where the points lie in no plane or a closed section sweeps
    /// no area; [`FrameFailure::Flat`] where today's skin leaves along the plane.
    pub fn of(
        points: &[Vec3],
        leaves: &[Vec3],
        closed: bool,
        winding: impl Fn(Vec3) -> Option<f64>,
    ) -> std::result::Result<Self, FrameFailure> {
        let plane = plane_of(points).ok_or(FrameFailure::OffPlane)?;
        let height: f64 = leaves.iter().map(|l| l.dot(plane)).sum();
        let n = if height > 0.0 {
            plane
        } else if height < 0.0 {
            -plane
        } else {
            return Err(FrameFailure::Flat);
        };
        let counter = if closed {
            winding(n)
                .filter(|a| *a != 0.0)
                .ok_or(FrameFailure::OffPlane)?
                > 0.0
        } else {
            true
        };
        Ok(Self { n, counter })
    }

    /// The section's outward normal in its plane at the unit tangent `t` (along the section's
    /// parameter): `t × n` counter-clockwise (and for an open section), `n × t` otherwise.
    pub fn outward(&self, t: Vec3) -> Vec3 {
        if self.counter {
            t.cross(self.n)
        } else {
            self.n.cross(t)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;
    use crate::nurbs::b_spline_surface::SurfParamType;
    use crate::nurbs::knots::Side;
    use crate::nurbs::math::NOW;

    const UP: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    /// A polyline `x -> (x + shift, 0, z)` over three spans, degree 1.
    fn line(z: f64, shift: f64) -> Curve {
        let pts = (0..4u8)
            .map(|j| CPoint::new(f64::from(j) + shift, 0.0, z, NOW))
            .collect();
        Curve::new(pts, 1, vec![0.0, 0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0, 1.0]).unwrap()
    }

    /// A quarter circle of radius `r` about the z axis at height `z`, rational quadratic.
    fn quarter(z: f64, r: f64) -> Curve {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let pts = vec![
            CPoint::new(r, 0.0, z, 1.0),
            CPoint::new(r * w, r * w, z * w, w),
            CPoint::new(0.0, r, z, 1.0),
        ];
        Curve::new(pts, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap()
    }

    /// A cubic at height `z` with one interior knot `knot`: control points along x, bowed in y.
    fn bowed(z: f64, knot: f64) -> BSplineCurve {
        let pts = (0..5u8)
            .map(|j| {
                let x = f64::from(j);
                CPoint::new(x, x * (4.0 - x) / 4.0, z, NOW)
            })
            .collect();
        let knots = vec![0.0, 0.0, 0.0, 0.0, knot, 1.0, 1.0, 1.0, 1.0];
        BSplineCurve::from_gw_nurb(3, &Curve::new(pts, 3, knots).unwrap())
    }

    /// The chord-ends skin is wrapped on the knots its sections were made compatible on: a
    /// knot a billionth from another section's (under the kernel's knot resolution) becomes
    /// that one, and one farther apart is kept, so the wrap's knot fix-up moves nothing; each
    /// section's knot map is kept.
    #[test]
    fn the_chord_ends_skin_keeps_the_knots_it_is_made_on() {
        let res = crate::math::EFF_ZERO_PARAM;
        let far = 0.5 + 2.0 * res;
        let sections = [bowed(0.0, 0.5), bowed(1.0, 0.5 + 1e-9), bowed(3.0, far)];
        let (s, maps) =
            skinned_surface_with_chord_ends(&sections, [true, false], 2, 0.0, None, false, true)
                .unwrap();
        let (u, _) = s.knots(SurfParamType::U, None).unwrap();
        let (v, _) = s.knots(SurfParamType::V, None).unwrap();
        let along = [0.0, 0.5, far, 1.0];
        assert!(
            u == along || v == along,
            "the knots along the sections are {u:?} and {v:?}, not {along:?}"
        );
        let maps = maps.unwrap();
        assert_eq!(maps.len(), 3);
        assert!(maps.iter().all(Option::is_some));
    }

    /// The chord end condition's checks of its sections name their cause.
    #[test]
    fn chord_ends_refuse_one_section_and_coincident_sections_by_name() {
        let one = skinned_surface_with_chord_ends(
            &[bowed(0.0, 0.5)],
            [true, false],
            2,
            0.0,
            None,
            false,
            false,
        )
        .unwrap_err();
        assert_eq!(
            one.sweep_failure(),
            Some(&SweepFailure::LoftChordEndSections { sections: 1 })
        );
        let same = [bowed(0.0, 0.5), bowed(1.0, 0.5), bowed(1.0, 0.5)];
        let e = skinned_surface_with_chord_ends(&same, [false, true], 2, 0.0, None, false, false)
            .unwrap_err();
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput, "{e}");
        assert_eq!(
            e.sweep_failure(),
            Some(&SweepFailure::LoftChordEndNoStep { end: 1 }),
            "{e}"
        );
    }

    fn tangent(weight: f64) -> EndTangent {
        EndTangent {
            direction: UP,
            weight,
            order: 1,
            angle: 0.0,
            by_control_points: false,
        }
    }

    #[test]
    fn two_sections_are_the_hermite_rows() {
        // Sections 4 apart and 3 aside: every row's chord is 5. Both ends leave along z.
        let (w0, w1) = (0.9, 1.8);
        let mut cs = vec![line(0.0, 0.0), line(4.0, 3.0)];
        let s = skin_with_end_tangents(
            &mut cs,
            [Some(tangent(w0)), Some(tangent(w1))],
            3,
            0.0,
            Direction::U,
            None,
            false,
            None,
        )
        .unwrap();
        assert_eq!(s.degrees(), (3, 1));
        assert_eq!(s.u_knots(), [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
        for (j, x) in [0.0, 1.0, 2.0, 3.0].into_iter().enumerate() {
            let row: Vec<Vec3> = (0..4).map(|i| s.cpt(i, j).unwrap().to_euclid()).collect();
            // One Bezier span: P, P + D0 / 3, Q - D1 / 3, Q, with |D| = weight * chord.
            let want = [
                Vec3::new(x, 0.0, 0.0),
                Vec3::new(x, 0.0, w0 * 5.0 / 3.0),
                Vec3::new(x + 3.0, 0.0, 4.0 - w1 * 5.0 / 3.0),
                Vec3::new(x + 3.0, 0.0, 4.0),
            ];
            for (got, want) in row.iter().zip(want) {
                assert!((*got - want).length() < 1e-14, "{j}: {got:?} {want:?}");
            }
        }
    }

    #[test]
    fn weight_one_along_the_rows_is_the_straight_skin() {
        // Each row runs along z already: its Hermite cubic with the row's own speed at both
        // ends is the straight row, at thirds.
        let mut cs = vec![line(0.0, 0.0), line(6.0, 0.0)];
        let s = skin_with_end_tangents(
            &mut cs,
            [Some(tangent(1.0)), Some(tangent(1.0))],
            3,
            0.0,
            Direction::U,
            None,
            false,
            None,
        )
        .unwrap();
        for (j, x) in [0.0, 1.0, 2.0, 3.0].into_iter().enumerate() {
            for (i, z) in [0.0, 2.0, 4.0, 6.0].into_iter().enumerate() {
                let p = s.cpt(i, j).unwrap().to_euclid();
                assert!((p - Vec3::new(x, 0.0, z)).length() < 1e-14);
            }
        }
    }

    #[test]
    fn each_point_takes_its_own_length() {
        // The second section is tilted: its rows' chords run from 2 to 8.
        let far = Curve::new(
            (0..4u8)
                .map(|j| CPoint::new(f64::from(j), 0.0, 2.0 + 2.0 * f64::from(j), NOW))
                .collect(),
            1,
            vec![0.0, 0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0, 1.0],
        )
        .unwrap();
        let mut cs = vec![line(0.0, 0.0), far];
        let ends = [Some(tangent(1.5)), None];
        let s =
            skin_with_end_tangents(&mut cs, ends, 3, 0.0, Direction::U, None, false, None).unwrap();
        // One end condition and two sections: three conditions, a quadratic.
        assert_eq!(s.degrees(), (2, 1));
        for (j, x) in [0.0, 1.0, 2.0, 3.0].into_iter().enumerate() {
            let chord = 2.0 + 2.0 * x;
            let d = s.cpt(1, j).unwrap().to_euclid() - s.cpt(0, j).unwrap().to_euclid();
            // A quadratic Bezier's first leg is half its end derivative.
            assert!(
                (d - UP * (1.5 * chord / 2.0)).length() < 1e-14,
                "{j}: {d:?}"
            );
        }
    }

    #[test]
    fn rational_sections_leave_along_the_direction_everywhere() {
        let mut cs = vec![quarter(0.0, 2.0), quarter(3.0, 2.0), quarter(7.0, 3.0)];
        let ts = [0.0, 0.375, 1.0];
        let s = skin_with_end_tangents(
            &mut cs,
            [Some(tangent(0.7)), Some(tangent(1.2))],
            3,
            0.0,
            Direction::U,
            Some(&ts),
            false,
            None,
        )
        .unwrap();
        // Through every section.
        for (c, u) in cs.iter().zip(ts) {
            for v in [0.0, 0.3, 1.0] {
                let p = s.eval(u, v, Side::Left, Side::Left).unwrap();
                let q = c.eval(v, Side::Left).unwrap();
                assert!((p - q).length() < 1e-12, "{u} {v}");
            }
        }
        // The first two rows carry the first section's weights, so the weight does not change
        // across the end and the derivative there is a blend of the rows' own, all along z.
        for j in 0..3 {
            let (a, b) = (s.cpt(0, j).unwrap(), s.cpt(1, j).unwrap());
            assert!((a.w - b.w).abs() < 1e-15);
            let d = b.to_euclid() - a.to_euclid();
            assert!(
                d.z > 0.0 && d.cross(UP).length() < 1e-14 * d.length(),
                "{d:?}"
            );
            let (a, b) = (s.cpt(4, j).unwrap(), s.cpt(3, j).unwrap());
            assert!((a.w - b.w).abs() < 1e-15);
            let d = a.to_euclid() - b.to_euclid();
            assert!(
                d.z > 0.0 && d.cross(UP).length() < 1e-14 * d.length(),
                "{d:?}"
            );
        }
    }

    fn square(weight: f64, order: usize) -> EndTangent {
        EndTangent {
            direction: UP,
            weight,
            order,
            angle: 0.0,
            by_control_points: false,
        }
    }

    #[test]
    fn hermite_knots_average_the_parameters_with_each_end_repeated() {
        // Two sections, two derivatives at each end, cubic: the parameters 0 0 0 1 1 1 give
        // the interior knots (0 + 0 + 1) / 3 and (0 + 1 + 1) / 3.
        let k = hermite_knots(&[0.0, 1.0], 3, 2, 2).unwrap();
        let third = 1.0 / 3.0;
        assert_eq!(
            k,
            [0.0, 0.0, 0.0, 0.0, third, 2.0 * third, 1.0, 1.0, 1.0, 1.0]
        );
        // Three sections, three derivatives at the start, quartic: 0 0 0 0 0.25 1, so the one
        // interior knot is (0 + 0 + 0 + 0.25) / 4.
        let k = hermite_knots(&[0.0, 0.25, 1.0], 4, 3, 0).unwrap();
        assert_eq!(k.len(), 6 + 4 + 1);
        assert_eq!(k.get(5), Some(&0.0625));
        // As many derivatives as the degree would put a knot on the end; parameters that do
        // not increase have no interpolant.
        assert!(hermite_knots(&[0.0, 1.0], 3, 3, 0).is_err());
        assert!(hermite_knots(&[0.0, 0.0], 3, 2, 0).is_err());
        assert!(hermite_knots(&[0.0, f64::NAN], 3, 2, 0).is_err());
        assert!(hermite_knots(&[0.0], 3, 2, 0).is_err());
    }

    /// The derivatives across the sections (`d^k S / du^k`, `k` up to 3) at `(u, v)`.
    fn across(s: &Surface, u: f64, v: f64, side: Side) -> Vec<Vec3> {
        let d = s.derivs(u, v, side, Side::Left, false, 3, 0).unwrap();
        d.iter().map(|row| row[0]).collect()
    }

    #[test]
    fn higher_orders_leave_on_the_prism() {
        // Quarter circles (rational) at z = 0, 3 and 7, the last one larger: the start fixes
        // two derivatives, the end three. Along the whole of both end sections the skin leaves
        // along z with no bend across the section (G2 with the prism, the extrusion of the
        // section along z), and at the end with no change of that bend either (G3).
        let mut cs = vec![quarter(0.0, 2.0), quarter(3.0, 2.0), quarter(7.0, 3.0)];
        let ts = [0.0, 0.375, 1.0];
        let s = skin_with_end_tangents(
            &mut cs,
            [Some(square(0.7, 2)), Some(square(1.2, 3))],
            3,
            0.0,
            Direction::U,
            Some(&ts),
            false,
            None,
        )
        .unwrap();
        assert_eq!(s.degrees().0, 4);
        for (c, u) in cs.iter().zip(ts) {
            for v in [0.0, 0.3, 0.71, 1.0] {
                let p = s.eval(u, v, Side::Left, Side::Left).unwrap();
                let q = c.eval(v, Side::Left).unwrap();
                assert!((p - q).length() < 1e-12, "{u} {v}");
            }
        }
        for v in [0.0, 0.13, 0.5, 0.82, 1.0] {
            let [_, d1, d2, d3] = across(&s, 0.0, v, Side::Right)[..] else {
                panic!("four derivatives")
            };
            assert!(
                d1.z > 0.0 && d1.cross(UP).length() < 1e-12 * d1.length(),
                "{d1:?}"
            );
            assert!(d2.length() < 1e-9 * d1.length(), "start {v}: {d2:?}");
            // (the third is free at the start: two derivatives fixed)
            let _ = d3;
            let [_, d1, d2, d3] = across(&s, 1.0, v, Side::Left)[..] else {
                panic!("four derivatives")
            };
            assert!(
                d1.z > 0.0 && d1.cross(UP).length() < 1e-12 * d1.length(),
                "{d1:?}"
            );
            assert!(d2.length() < 1e-9 * d1.length(), "end {v}: {d2:?}");
            assert!(d3.length() < 1e-9 * d1.length(), "end {v}: {d3:?}");
        }
    }

    #[test]
    fn a_second_order_end_keeps_the_tangent_s_length() {
        // Two polylines 4 apart and 3 aside (every row's chord 5): the start fixes two
        // derivatives with weight 0.9, the end one with weight 1.8. The first derivative is
        // the weight times the row's speed (its chord over the parameter step 1) along z, at
        // both ends, as with a tangent alone; the second vanishes at the start only.
        let mut cs = vec![line(0.0, 0.0), line(4.0, 3.0)];
        let s = skin_with_end_tangents(
            &mut cs,
            [Some(square(0.9, 2)), Some(square(1.8, 1))],
            3,
            0.0,
            Direction::U,
            None,
            false,
            None,
        )
        .unwrap();
        assert_eq!(s.degrees(), (3, 1));
        for v in [0.0, 1.0 / 3.0, 0.5, 1.0] {
            let d = across(&s, 0.0, v, Side::Right);
            assert!((d[1] - UP * (0.9 * 5.0)).length() < 1e-12, "{:?}", d[1]);
            assert!(d[2].length() < 1e-12, "{:?}", d[2]);
            let d = across(&s, 1.0, v, Side::Left);
            assert!((d[1] - UP * (1.8 * 5.0)).length() < 1e-12, "{:?}", d[1]);
        }
    }

    #[test]
    fn an_order_outside_one_to_three_is_refused() {
        for order in [0, 4, usize::MAX] {
            let mut cs = vec![line(0.0, 0.0), line(4.0, 0.0)];
            let ends = [Some(square(1.0, order)), None];
            assert!(
                skin_with_end_tangents(&mut cs, ends, 3, 0.0, Direction::U, None, false, None)
                    .is_err(),
                "{order}"
            );
        }
        // Each order a square end asks for reaches the tangent as given.
        let z = |h: f64| Some((Point3::new(0.0, 0.0, h), UP));
        for order in 1..=SQUARE_MOST_ORDER {
            let end = SkinEnd::Square {
                weight: 1.0,
                order,
                by_control_points: false,
            };
            let [a, _] = end_tangents_of(&[z(0.0), z(1.0)], [end, SkinEnd::Free], 1e-6).unwrap();
            assert_eq!(a.map(|t| t.order), Some(order));
        }
    }

    #[test]
    fn v_curves_skin_the_same_surface_with_u_and_v_swapped() {
        let build = |dir| {
            let mut cs = vec![line(0.0, 0.0), line(4.0, 3.0), line(9.0, 1.0)];
            let ends = [Some(tangent(1.1)), Some(tangent(0.6))];
            skin_with_end_tangents(&mut cs, ends, 3, 0.0, dir, None, false, None).unwrap()
        };
        let (a, b) = (build(Direction::U), build(Direction::V));
        for (u, v) in [(0.0, 0.0), (0.2, 0.9), (0.5, 0.5), (1.0, 0.1)] {
            let p = a.eval(u, v, Side::Left, Side::Left).unwrap();
            let q = b.eval(v, u, Side::Left, Side::Left).unwrap();
            assert!((p - q).length() < 1e-13, "{u} {v}");
        }
    }

    #[test]
    fn given_parameters_set_the_speed() {
        // The first step is a quarter of the parameter: the straight row's speed is 4 chords.
        let mut cs = vec![line(0.0, 0.0), line(2.0, 0.0), line(8.0, 0.0)];
        let ts = [0.0, 0.25, 1.0];
        let s = skin_with_end_tangents(
            &mut cs,
            [Some(tangent(1.0)), Some(tangent(1.0))],
            3,
            0.0,
            Direction::U,
            Some(&ts),
            false,
            None,
        )
        .unwrap();
        let knots = s.u_knots().to_vec();
        let p = 3.0;
        let first = knots[4] - knots[1];
        let d = s.cpt(1, 0).unwrap().to_euclid() - s.cpt(0, 0).unwrap().to_euclid();
        assert!(
            (d * (p / first) - UP * (2.0 / 0.25)).length() < 1e-12,
            "{d:?}"
        );
    }

    #[test]
    fn a_square_end_leaves_to_the_side_of_the_next_section() {
        let z = |h: f64, n: f64| Some((Point3::new(0.0, 0.0, h), Vec3::new(0.0, 0.0, n)));
        let square = SkinEnd::Square {
            weight: 1.5,
            order: 1,
            by_control_points: false,
        };
        // Normals either way round: both ends run on upwards.
        for (n0, n1) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
            let planes = [z(0.0, n0), z(1.0, 1.0), z(5.0, n1)];
            let [a, b] = end_tangents_of(&planes, [square; 2], 1e-6).unwrap();
            assert_eq!(a, Some(tangent(1.5)));
            assert_eq!(b, Some(tangent(1.5)));
        }
        // Downwards, and one end only.
        let planes = [z(0.0, 1.0), z(-2.0, 1.0)];
        let [a, b] = end_tangents_of(&planes, [square, SkinEnd::Free], 1e-6).unwrap();
        assert_eq!(a.map(|t| t.direction), Some(-UP));
        assert_eq!(b, None);
        // Free ends ask nothing of the sections.
        let free = end_tangents_of(&[None, None], [SkinEnd::Free; 2], 1e-6).unwrap();
        assert_eq!(free, [None, None]);
    }

    #[test]
    fn a_square_end_with_no_side_to_leave_to_is_refused() {
        let at = |x: f64, h: f64| Some((Point3::new(x, 0.0, h), UP));
        let square = [
            SkinEnd::Square {
                weight: 1.0,
                order: 1,
                by_control_points: false,
            },
            SkinEnd::Free,
        ];
        // The neighbour's centre in the plane, within the tolerance of it, or nowhere.
        for h in [0.0, 5e-7, -5e-7, f64::NAN] {
            let planes = [at(0.0, 0.0), at(9.0, h)];
            assert!(end_tangents_of(&planes, square, 1e-6).is_err(), "{h}");
        }
        assert!(end_tangents_of(&[at(0.0, 0.0), at(9.0, 2e-6)], square, 1e-6).is_ok());
        // Not planar, or not two sections.
        assert!(end_tangents_of(&[None, at(0.0, 1.0)], square, 1e-6).is_err());
        assert!(end_tangents_of(&[at(0.0, 0.0), None], square, 1e-6).is_err());
        assert!(end_tangents_of(&[at(0.0, 0.0)], square, 1e-6).is_err());
        assert!(end_tangents_of(&[], square, 1e-6).is_err());
    }

    #[test]
    fn curve_section_plane_finds_planar_curved_sections_and_refuses_others() {
        let k = Kernel::default();
        // Quarter circle of radius 2 in z = 3: normal along ±z, exact arc-length centroid at
        // (4 / pi, 4 / pi, 3) lies inside the certified enclosure box.
        let q = BSplineCurve::from_nurb(quarter(3.0, 2.0), 3, false);
        let ([cx, cy, cz], normal) = curve_section_plane_box(&k, &q, 1e-6, 1e-7)
            .unwrap()
            .unwrap();
        assert!(normal.z.abs() > 1.0 - 1e-12, "{normal:?}");
        let want = 4.0 / std::f64::consts::PI;
        assert!(cx.lo <= want && want <= cx.hi, "cx={cx:?} want={want}");
        assert!(cy.lo <= want && want <= cy.hi, "cy={cy:?} want={want}");
        assert!(cz.lo <= 3.0 && 3.0 <= cz.hi, "cz={cz:?}");
        assert!((cx.hi - cx.lo) <= 2.1e-7 && (cy.hi - cy.lo) <= 2.1e-7);

        // Two-span L-shaped polyline (0,0,5)->(4,0,5)->(4,4,5): exact arc-length centroid (3, 1, 5).
        let l_curve = BSplineCurve::from_nurb(
            Curve::new(
                vec![
                    CPoint::from_point(Vec3::new(0.0, 0.0, 5.0)),
                    CPoint::from_point(Vec3::new(4.0, 0.0, 5.0)),
                    CPoint::from_point(Vec3::new(4.0, 4.0, 5.0)),
                ],
                1,
                vec![0.0, 0.0, 0.5, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        );
        let ([cx, cy, cz], normal) = curve_section_plane_box(&k, &l_curve, 1e-6, 1e-9)
            .unwrap()
            .unwrap();
        assert!(normal.z.abs() > 1.0 - 1e-12, "{normal:?}");
        assert!(cx.lo <= 3.0 && 3.0 <= cx.hi && (cx.hi - cx.lo) < 1e-11);
        assert!(cy.lo <= 1.0 && 1.0 <= cy.hi && (cy.hi - cy.lo) < 1e-11);
        assert!(cz.lo <= 5.0 && 5.0 <= cz.hi && (cz.hi - cz.lo) < 1e-11);

        // In-plane translation by 1e11 along X in z = 0 stays planar (per-component rounding).
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let far_x = 1e11;
        let far_q = BSplineCurve::from_nurb(
            Curve::new(
                vec![
                    CPoint::new(far_x + 2.0, 0.0, 0.0, 1.0),
                    CPoint::new((far_x + 2.0) * w, 2.0 * w, 0.0, w),
                    CPoint::new(far_x, 2.0, 0.0, 1.0),
                ],
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        );
        let ([_, _, cz], normal) = curve_section_plane_box(&k, &far_q, 1e-6, 1e-4)
            .unwrap()
            .unwrap();
        assert!(normal.z.abs() > 1.0 - 1e-12, "{normal:?}");
        assert!(
            cz.lo <= 0.0 && 0.0 <= cz.hi && (cz.hi - cz.lo) <= 2.1e-4,
            "{cz:?}"
        );

        // Straight line spans no unique plane; non-planar spline lies in no plane.
        let straight = BSplineCurve::from_nurb(line(0.0, 0.0), 3, false);
        assert_eq!(
            curve_section_plane_box(&k, &straight, 1e-6, 1e-4).unwrap(),
            None
        );

        let twisted = BSplineCurve::from_nurb(
            Curve::new(
                vec![
                    CPoint::from_point(Vec3::new(0.0, 0.0, 0.0)),
                    CPoint::from_point(Vec3::new(10.0, 0.0, 0.0)),
                    CPoint::from_point(Vec3::new(10.0, 10.0, 0.0)),
                    CPoint::from_point(Vec3::new(0.0, 10.0, 1.0)),
                ],
                3,
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        );
        assert_eq!(
            curve_section_plane_box(&k, &twisted, 1e-6, 1e-4).unwrap(),
            None
        );

        // Non-positive weight and non-finite coordinates are refused as typed errors (not None).
        let bad_weight = BSplineCurve::from_nurb(
            Curve::new(
                vec![
                    CPoint::new(0.0, 0.0, 0.0, 1.0),
                    CPoint::new(1.0, 1.0, 0.0, -0.5),
                    CPoint::new(2.0, 0.0, 0.0, 1.0),
                ],
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        );
        assert!(matches!(
            curve_section_plane_box(&k, &bad_weight, 1e-6, 1e-4),
            Err(SolidError::InvalidInput { .. })
        ));

        let nan_curve = BSplineCurve::from_nurb(
            Curve::new(
                vec![
                    CPoint::from_point(Vec3::new(0.0, 0.0, 0.0)),
                    CPoint::from_point(Vec3::new(f64::NAN, 1.0, 0.0)),
                    CPoint::from_point(Vec3::new(2.0, 0.0, 0.0)),
                ],
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        );
        assert!(matches!(
            curve_section_plane_box(&k, &nan_curve, 1e-6, 1e-4),
            Err(SolidError::InvalidInput { .. })
        ));

        let huge_curve = BSplineCurve::from_nurb(
            Curve::new(
                vec![
                    CPoint::from_point(Vec3::new(0.0, 0.0, 0.0)),
                    CPoint::from_point(Vec3::new(1e200, 0.0, 0.0)),
                    CPoint::from_point(Vec3::new(0.0, 1e200, 0.0)),
                ],
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        );
        assert!(curve_section_plane_box(&k, &huge_curve, 1e-6, 1e-4).is_err());

        // Cancellation is honoured inside the plane and centroid loops.
        let mut kc = Kernel::default();
        kc.set_cancel_token(crate::kernel::CancelToken::after_polls(1));
        let err = curve_section_plane_box(&kc, &q, 1e-6, 1e-7).unwrap_err();
        assert!(err.is_cancelled(), "expected Cancelled, got {err:?}");
    }

    #[test]
    fn open_end_tangents_certifies_side_near_tolerance_boundary() {
        let k = Kernel::default();
        let half = 80.0_f64.to_radians();
        let (cos_h, sin_h) = (det::cos(half), det::sin(half));
        let inv_sqrt2 = std::f64::consts::FRAC_1_SQRT_2;
        let r = 10.0;
        let wide_arc_at = |c: f64| {
            let p_end = c - r * cos_h * inv_sqrt2;
            let p_apex = c - (r / cos_h) * inv_sqrt2;
            BSplineCurve::from_nurb(
                Curve::new(
                    vec![
                        CPoint::new(p_end, r * sin_h, p_end, 1.0),
                        CPoint::new(p_apex * cos_h, 0.0, p_apex * cos_h, cos_h),
                        CPoint::new(p_end, -r * sin_h, p_end, 1.0),
                    ],
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                )
                .unwrap(),
                3,
                false,
            )
        };
        let base = BSplineCurve::from_nurb(quarter(0.0, 5.0), 3, false);
        let sq = [
            SkinEnd::Square {
                weight: 1.0,
                order: 1,
                by_control_points: false,
            },
            SkinEnd::Free,
        ];
        // Exact arc-length centroid of the 160-degree arc on z = x has
        // z_exact = c - r * (sin(half) / half) / sqrt(2).
        let exact_offset = r * (sin_h / half) * inv_sqrt2;
        // Exact centroid at z = -2.0e-6 (outside tol = 1e-6 on the negative side): a fixed
        // 8-point Gauss rule would flip to +1.1e-5, while the certified enclosure proves -UP.
        let neg = wide_arc_at(exact_offset - 2.0e-6);
        let [a, b] = open_end_tangents(&k, &[base.clone(), neg], sq, 1e-6).unwrap();
        assert_eq!(a.map(|t| t.direction), Some(-UP));
        assert_eq!(b, None);
        // Exact centroid at z = +2.0e-6 proves +UP.
        let pos = wide_arc_at(exact_offset + 2.0e-6);
        let [a, _] = open_end_tangents(&k, &[base.clone(), pos], sq, 1e-6).unwrap();
        assert_eq!(a.map(|t| t.direction), Some(UP));
        // Exact centroid at z = +5e-7 (within tol = 1e-6) is refused as having no side.
        let in_plane = wide_arc_at(exact_offset + 5e-7);
        let err = open_end_tangents(&k, &[base, in_plane], sq, 1e-6).unwrap_err();
        assert!(
            err.to_string().contains("no side to leave to"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn open_end_tangents_preserves_side_under_large_world_translation() {
        let k = Kernel::default();
        let l_profile = |z: f64| {
            BSplineCurve::from_nurb(
                Curve::new(
                    vec![
                        CPoint::from_point(Vec3::new(0.0, 0.0, z)),
                        CPoint::from_point(Vec3::new(10.0, 0.0, z)),
                        CPoint::from_point(Vec3::new(10.0, 10.0, z)),
                    ],
                    1,
                    vec![0.0, 0.0, 0.5, 1.0, 1.0],
                )
                .unwrap(),
                3,
                false,
            )
        };
        let z0 = 700_000_000.0;
        let dz = 1.013_278_961_181_640_6e-5;
        let sq = [
            SkinEnd::Square {
                weight: 1.0,
                order: 1,
                by_control_points: false,
            },
            SkinEnd::Free,
        ];
        let [a, b] = open_end_tangents(&k, &[l_profile(z0), l_profile(z0 + dz)], sq, 1e-5).unwrap();
        assert_eq!(a.map(|t| t.direction), Some(UP));
        assert_eq!(b, None);
    }

    #[test]
    fn open_end_tangents_measures_height_from_plane_origin_not_end_centroid() {
        let k = Kernel::default();
        let tol = 1e-4;
        // End curve certified planar within tol with plane origin (0,0,0) and normal +Z, while
        // its last control point sits at z = -0.9*tol so its centroid sits strictly below z = 0.
        let tilted_end = BSplineCurve::from_nurb(
            Curve::new(
                vec![
                    CPoint::from_point(Vec3::new(0.0, 0.0, 0.0)),
                    CPoint::from_point(Vec3::new(4.0, 0.0, 0.0)),
                    CPoint::from_point(Vec3::new(0.0, 3.0, 0.0)),
                    CPoint::from_point(Vec3::new(2.0, 1.0, -0.9 * tol)),
                ],
                3,
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        );
        let sq = [
            SkinEnd::Square {
                weight: 1.0,
                order: 1,
                by_control_points: false,
            },
            SkinEnd::Free,
        ];
        // A neighbour at z = 0.99 * tol is within tol of the end section's plane origin and must
        // be refused, matching end_tangents_of.
        let near = BSplineCurve::from_nurb(quarter(0.99 * tol, 5.0), 3, false);
        let err = open_end_tangents(&k, &[tilted_end.clone(), near], sq, tol).unwrap_err();
        assert!(
            err.to_string().contains("no side to leave to"),
            "expected refusal within tol of plane origin, got: {err}"
        );
        // Past tol (z = 1.5 * tol) proves +UP.
        let clear = BSplineCurve::from_nurb(quarter(1.5 * tol, 5.0), 3, false);
        let [a, b] = open_end_tangents(&k, &[tilted_end, clear], sq, tol).unwrap();
        assert_eq!(a.map(|t| t.direction), Some(UP));
        assert_eq!(b, None);
    }

    #[test]
    fn a_strip_point_that_overflows_is_refused() {
        // The derivative is finite, the moved point is not: sections near the lowest z, each
        // row 1e150 long along x over the parameter step 1e-155 (speed 1e305), weight 10
        // (a derivative of 1e306), and the start's strip moved that far below -1.79e308.
        let low = -1.79e308;
        let mut cs = vec![line(low, 0.0), line(low, 1e150)];
        let ts = [0.0, 1e-155];
        let ends = [
            Some(EndTangent {
                direction: UP,
                weight: 10.0,
                order: 1,
                angle: 0.0,
                by_control_points: false,
            }),
            None,
        ];
        let e = skin_with_end_tangents(&mut cs, ends, 3, 0.0, Direction::U, Some(&ts), false, None)
            .unwrap_err();
        assert!(
            matches!(e, SolidError::InvalidInput { reason, .. }
                if reason == "an end derivative that is not a finite number"),
            "{e:?}"
        );
    }

    #[test]
    fn hostile_end_conditions_are_refused() {
        let cs = || vec![line(0.0, 0.0), line(4.0, 0.0)];
        let run = |ends, dir, params: Option<&[f64]>| {
            skin_with_end_tangents(&mut cs(), ends, 3, 0.0, dir, params, false, None)
        };
        let t = |direction, weight| {
            Some(EndTangent {
                direction,
                weight,
                order: 1,
                angle: 0.0,
                by_control_points: false,
            })
        };
        assert!(run([None, None], Direction::U, None).is_err());
        assert!(run([Some(tangent(1.0)), None], Direction::UV, None).is_err());
        for weight in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(
                run([t(UP, weight), None], Direction::U, None).is_err(),
                "{weight}"
            );
        }
        // A finite weight whose derivative overflows.
        assert!(run([t(UP, f64::MAX), None], Direction::U, None).is_err());
        assert!(run([None, t(UP, f64::MAX)], Direction::U, None).is_err());
        for direction in [Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 1.0)] {
            assert!(run([None, t(direction, 1.0)], Direction::U, None).is_err());
        }
        assert!(run(
            [Some(tangent(1.0)), None],
            Direction::U,
            Some(&[0.0, 0.5, 1.0])
        )
        .is_err());
        assert!(run([Some(tangent(1.0)), None], Direction::U, Some(&[0.0, 0.0])).is_err());
        assert!(run(
            [Some(tangent(1.0)), None],
            Direction::U,
            Some(&[0.0, f64::NAN])
        )
        .is_err());
        let one = &mut [line(0.0, 0.0)];
        let ends = [Some(tangent(1.0)), None];
        assert!(
            skin_with_end_tangents(one, ends, 3, 0.0, Direction::U, None, false, None).is_err()
        );
    }

    /// Today's skin through `cs` (no end condition, degree as the loft takes it).
    fn natural(cs: &[Curve]) -> Surface {
        let deg = (cs.len() - 1).min(3);
        let mut opt = crate::nurbs::srf_adv::p5::SkinBoundaryOptions {
            deg,
            dir: Direction::U,
            ..Default::default()
        };
        crate::nurbs::srf_adv::p5::create_skin_srf_boundary_continuity(&mut cs.to_vec(), &mut opt)
            .unwrap()
    }

    /// Both ends at angle 0 and strength 1 give today's skin: it lies in the space of the
    /// conditioned one (cubic on the knots of `knot_vector_end_derivs` at today's parameters)
    /// and meets the same conditions. Today's skin is the production one
    /// (`BSplineSurface::create_skinned_surface`, as the loft builds it) and the conditioned one
    /// its production wrapper. Rational sections at uneven heights, 2, 3 and 5 of them (today's
    /// skin of degree 1, 2 and 3).
    #[test]
    fn default_leaves_give_todays_skin() {
        use crate::nurbs::b_spline_surface_n_lib::p2::SkinnedSurfaceOptions;
        let all = [(0.0, 2.0), (3.0, 2.5), (5.0, 1.5), (9.0, 3.0), (10.0, 2.0)];
        let k = Kernel::default();
        for count in [2, 3, 5] {
            let cs: Vec<BSplineCurve> = all[..count]
                .iter()
                .map(|&(z, r)| BSplineCurve::from_gw_nurb(3, &quarter(z, r)))
                .collect();
            let today = BSplineSurface::create_skinned_surface(
                &k,
                &cs,
                SkinnedSurfaceOptions {
                    approx_tol: 0.0,
                    degree: 3,
                    deriv_surfs: Some([None, None]),
                    ..Default::default()
                },
            )
            .unwrap();
            let (s, _) = skinned_surface_leaving(
                &cs,
                &today,
                [Leave::default(); 2],
                0.0,
                None,
                false,
                false,
            )
            .unwrap();
            let (s, today) = (s.gw_nurb().unwrap(), today.gw_nurb().unwrap());
            assert_eq!(s.degrees().0, 3);
            for i in 0..=10 {
                for j in 0..=10 {
                    let (u, v) = (f64::from(i) / 10.0, f64::from(j) / 10.0);
                    let p = s.eval(u, v, Side::Left, Side::Left).unwrap();
                    let q = today.eval(u, v, Side::Left, Side::Left).unwrap();
                    assert!((p - q).length() < 1e-9, "{count} sections at {u} {v}");
                }
            }
        }
    }

    /// A circle of radius 5 (z = 0) lofted to one of radius 10 (z = 10) on the same axis, both
    /// ends at an angle: a surface of revolution. Today's skin is the cone, its derivative
    /// across the sections (5 outwards, 10 up) at both ends. Turned by `a` at the first section
    /// it is (5 cos a + 10 sin a, 10 cos a - 5 sin a); at the last, where the angle turns the
    /// direction back into the loft, (5 cos a - 10 sin a, 10 cos a + 5 sin a). The meridian is
    /// the cubic Hermite from (5, 0) to (10, 10) with those two derivatives, at every parameter
    /// around: at the quarters' joints, between them, and at both sides of a joint the normal
    /// is one.
    #[test]
    fn an_angle_keeps_coaxial_circles_a_surface_of_revolution() {
        let cs = [circle(0.0, 0.0, 5.0), circle(0.0, 10.0, 10.0)];
        let today = natural(&cs);
        let a = 30.0 * std::f64::consts::PI / 180.0;
        let leave = Leave {
            angle: a,
            strength: 1.0,
        };
        let skin =
            skin_leaving(&mut cs.to_vec(), &today, [leave; 2], 0.0, None, false, None).unwrap();
        let (cos, sin) = (det::cos(a), det::sin(a));
        let first = (5.0 * cos + 10.0 * sin, 10.0 * cos - 5.0 * sin);
        let last = (5.0 * cos - 10.0 * sin, 10.0 * cos + 5.0 * sin);
        for i in 0..=8 {
            let v = f64::from(i) / 8.0;
            let (h0, h1) = (v * v * (2.0 * v - 3.0) + 1.0, v * v * (3.0 - 2.0 * v));
            let (g0, g1) = (v * (1.0 - v) * (1.0 - v), v * v * (v - 1.0));
            let radius = 5.0 * h0 + 10.0 * h1 + first.0 * g0 + last.0 * g1;
            let height = 10.0 * h1 + first.1 * g0 + last.1 * g1;
            for j in 0..=16 {
                let u = f64::from(j) / 16.0;
                let p = skin.eval(v, u, Side::Left, Side::Left).unwrap();
                let got = (p.x * p.x + p.y * p.y).sqrt();
                assert!(
                    (got - radius).abs() < 1e-9 && (p.z - height).abs() < 1e-9,
                    "at {u} {v}: radius {got} height {}, not {radius} {height}",
                    p.z
                );
            }
            for joint in [0.25, 0.5, 0.75] {
                let normal = |side| {
                    let d = skin
                        .derivs(v, joint, Side::Left, side, false, 1, 1)
                        .unwrap();
                    d[1][0].cross(d[0][1]).unitize().unwrap()
                };
                let (l, r) = (normal(Side::Left), normal(Side::Right));
                assert!(
                    (l - r).length() < 1e-9,
                    "crease at {joint} {v}: {l:?} {r:?}"
                );
            }
        }
    }

    /// A 100 x 100 square (z = 0, a closed polyline from (50, -50) counter-clockwise) lofted
    /// to a circle of radius 30 (z = 80, four rational quarters from -45 degrees), the square
    /// end at 30 degrees. At the middle of a side the skin leaves turned by exactly 30 degrees
    /// about the side from today's ruled skin, outward; at a corner the two walls share one
    /// derivative across the section, and each wall's tangent plane is turned by 30 degrees
    /// about its own side (the corner rule).
    #[test]
    fn an_angle_turns_a_square_end_about_its_sides() {
        let square = Curve::new(
            [
                (50.0, -50.0),
                (50.0, 50.0),
                (-50.0, 50.0),
                (-50.0, -50.0),
                (50.0, -50.0),
            ]
            .iter()
            .map(|&(x, y)| CPoint::new(x, y, 0.0, NOW))
            .collect(),
            1,
            vec![0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0],
        )
        .unwrap();
        let (r, c, h) = (30.0, std::f64::consts::FRAC_1_SQRT_2, 80.0);
        let rim = |x: f64, y: f64| CPoint::new(r * x, r * y, h, 1.0);
        let apex = |x: f64, y: f64| CPoint::new(r * x, r * y, h * c, c);
        let circle = Curve::new(
            vec![
                rim(c, -c),
                apex(1.0, 0.0),
                rim(c, c),
                apex(0.0, 1.0),
                rim(-c, c),
                apex(-1.0, 0.0),
                rim(-c, -c),
                apex(0.0, -1.0),
                rim(c, -c),
            ],
            2,
            vec![
                0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
            ],
        )
        .unwrap();
        let cs = vec![square, circle];
        let today = natural(&cs);
        let turn = 30f64.to_radians();
        let leaves = [
            Leave {
                angle: turn,
                strength: 1.0,
            },
            Leave::default(),
        ];
        let s = skin_leaving(&mut cs.clone(), &today, leaves, 0.0, None, false, None).unwrap();
        let across = |surface: &Surface, v: f64, side: Side| {
            surface
                .derivs(0.0, v, Side::Left, side, false, 1, 1)
                .unwrap()[1][0]
        };
        // The leaving direction's angle about a side, from the plane's normal (up, into the
        // loft) towards the side's outward normal.
        let tilt = |d: Vec3, out: Vec3| det::atan2(d.dot(out), d.dot(UP));
        let east = Vec3::new(1.0, 0.0, 0.0);
        let north = Vec3::new(0.0, 1.0, 0.0);
        // The middle of the side x = 50.
        let (now, was) = (
            across(&s, 0.125, Side::Left),
            across(&today, 0.125, Side::Left),
        );
        assert!(
            (tilt(now, east) - tilt(was, east) - turn).abs() < 1e-9,
            "{now:?} {was:?}"
        );
        // The corner (50, 50), between the side x = 50 and the side y = 50.
        let (left, right) = (across(&s, 0.25, Side::Left), across(&s, 0.25, Side::Right));
        assert!(
            (left - right).length() < 1e-9 * left.length(),
            "{left:?} {right:?}"
        );
        let was = across(&today, 0.25, Side::Left);
        for out in [east, north] {
            assert!(
                (tilt(left, out) - tilt(was, out) - turn).abs() < 1e-9,
                "{out:?}: {left:?} {was:?}"
            );
        }
    }

    /// The mirror of [`an_angle_turns_a_square_end_about_its_sides`] at the last section: a
    /// circle of radius 30 (z = 0) lofted to the 100 x 100 square (z = 80), the square end at
    /// 30 degrees and strength 1.5. At the middle of the side x = 50 the skin leaves the square
    /// into the loft (down) turned by exactly 30 degrees outward from today's, and the part of
    /// that derivative square to the side is 1.5 times today's: the angle's sign and the
    /// strength act at the last section as at the first.
    #[test]
    fn a_leave_at_the_last_section_acts_as_at_the_first() {
        let (r, c) = (30.0, std::f64::consts::FRAC_1_SQRT_2);
        let rim = |x: f64, y: f64| CPoint::new(r * x, r * y, 0.0, 1.0);
        let apex = |x: f64, y: f64| CPoint::new(r * x, r * y, 0.0, c);
        let circle = Curve::new(
            vec![
                rim(c, -c),
                apex(1.0, 0.0),
                rim(c, c),
                apex(0.0, 1.0),
                rim(-c, c),
                apex(-1.0, 0.0),
                rim(-c, -c),
                apex(0.0, -1.0),
                rim(c, -c),
            ],
            2,
            vec![
                0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
            ],
        )
        .unwrap();
        let square = Curve::new(
            [
                (50.0, -50.0),
                (50.0, 50.0),
                (-50.0, 50.0),
                (-50.0, -50.0),
                (50.0, -50.0),
            ]
            .iter()
            .map(|&(x, y)| CPoint::new(x, y, 80.0, NOW))
            .collect(),
            1,
            vec![0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0],
        )
        .unwrap();
        let cs = vec![circle, square];
        let today = natural(&cs);
        let turn = 30f64.to_radians();
        let leaves = [
            Leave::default(),
            Leave {
                angle: turn,
                strength: 1.5,
            },
        ];
        let s = skin_leaving(&mut cs.clone(), &today, leaves, 0.0, None, false, None).unwrap();
        // Into the loft at the last section: down, against the derivative across.
        let into = |surface: &Surface| {
            -surface
                .derivs(1.0, 0.125, Side::Right, Side::Left, false, 1, 1)
                .unwrap()[1][0]
        };
        let (now, was) = (into(&s), into(&today));
        let (down, east) = (-UP, Vec3::new(1.0, 0.0, 0.0));
        let tilt = |d: Vec3| det::atan2(d.dot(east), d.dot(down));
        assert!(
            (tilt(now) - tilt(was) - turn).abs() < 1e-9,
            "{now:?} {was:?}"
        );
        // Square to the side (the side runs along y).
        let across = |d: Vec3| Vec3::new(d.x, 0.0, d.z).length();
        assert!(
            (across(now) - 1.5 * across(was)).abs() < 1e-9 * across(was),
            "{now:?} {was:?}"
        );
    }

    /// The winding an end's outward normal is taken from depends on the section, not on how its
    /// parameter runs: a straight-sided loop through (0, 0), (4, 0), (4, 4), (2, 1), (0, 4)
    /// sweeps twice the area 20 about +z whether its control points weigh 1 each or 0.002, 50,
    /// 0.002, 0.002, 50, 0.002 (a rational degree 1 curve, the same polygon run at very uneven
    /// speeds, where eight Gauss points a span miss most of each side).
    #[test]
    fn the_winding_of_a_section_does_not_follow_its_weights() {
        let corners = [
            (0.0, 0.0),
            (4.0, 0.0),
            (4.0, 4.0),
            (2.0, 1.0),
            (0.0, 4.0),
            (0.0, 0.0),
        ];
        let loop_of = |weights: [f64; 6]| {
            let pts = corners
                .iter()
                .zip(weights)
                .map(|(&(x, y), w)| CPoint::new(x * w, y * w, 0.0, w))
                .collect();
            Curve::new(pts, 1, vec![0.0, 0.0, 0.2, 0.4, 0.6, 0.8, 1.0, 1.0]).unwrap()
        };
        for weights in [[1.0; 6], [0.002, 50.0, 0.002, 0.002, 50.0, 0.002]] {
            let area = winding(&loop_of(weights), UP).unwrap();
            assert!((area - 20.0).abs() < 1e-9, "{weights:?}: {area}");
        }
    }

    /// A full circle of radius `r` about `(cx, 0, z)`, counter-clockwise about z: four rational
    /// quadratic quarters.
    fn circle(cx: f64, z: f64, r: f64) -> Curve {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let corner = [
            (1.0, 0.0),
            (1.0, 1.0),
            (0.0, 1.0),
            (-1.0, 1.0),
            (-1.0, 0.0),
            (-1.0, -1.0),
            (0.0, -1.0),
            (1.0, -1.0),
            (1.0, 0.0),
        ];
        let pts = corner
            .iter()
            .enumerate()
            .map(|(j, (x, y))| {
                let wj = if j % 2 == 1 { w } else { 1.0 };
                CPoint::new((cx + r * x) * wj, r * y * wj, z * wj, wj)
            })
            .collect();
        let k = vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ];
        Curve::new(pts, 2, k).unwrap()
    }

    /// A square of side `2 h` about the z axis at height `z`, counter-clockwise about z, degree 1.
    fn square_loop(z: f64, h: f64) -> Curve {
        let pts = [(-h, -h), (h, -h), (h, h), (-h, h), (-h, -h)]
            .iter()
            .map(|(x, y)| CPoint::new(*x, *y, z, NOW))
            .collect();
        Curve::new(pts, 1, vec![0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0]).unwrap()
    }

    fn drafted(angle_deg: f64, order: usize) -> EndTangent {
        EndTangent {
            direction: UP,
            weight: 1.0,
            order,
            angle: angle_deg.to_radians(),
            by_control_points: false,
        }
    }

    #[test]
    fn a_drafted_end_leaves_along_the_cone_of_its_circle() {
        // A circle of radius 10 lofted to one of radius 5 off to the side, 20 above: drafted
        // 5 degrees in at the start (the cone that narrows going up), 8 out at the end (into
        // the last section, so towards the centre on the way out of the skin). All along both
        // ends the skin leaves along the cone's ruling through each point, at every order;
        // past the first derivative, the asked ones vanish (the rulings are straight).
        for (o0, o1) in [(1, 1), (2, 3), (3, 2)] {
            let mut cs = vec![circle(0.0, 0.0, 10.0), circle(2.0, 20.0, 5.0)];
            let s = skin_with_end_tangents(
                &mut cs,
                [Some(drafted(-5.0, o0)), Some(drafted(8.0, o1))],
                3,
                0.0,
                Direction::U,
                None,
                false,
                None,
            )
            .unwrap();
            for (u, side, centre, radius, angle, sign, order) in [
                (
                    0.0,
                    Side::Right,
                    Vec3::new(0.0, 0.0, 0.0),
                    10.0,
                    -5.0_f64,
                    1.0,
                    o0,
                ),
                (
                    1.0,
                    Side::Left,
                    Vec3::new(2.0, 0.0, 20.0),
                    5.0,
                    8.0,
                    -1.0,
                    o1,
                ),
            ] {
                let (sin, cos) = det::sin_cos(angle.to_radians());
                for v in [0.0, 0.07, 0.19, 0.25, 0.33, 0.5, 0.61, 0.875, 0.99] {
                    let p = s.eval(u, v, Side::Left, Side::Left).unwrap();
                    assert!(((p - centre).length() - radius).abs() < 1e-9, "{u} {v}");
                    // The cone's ruling the skin runs along across the section (up the
                    // sections): in going up at the start; at the end, out going down into
                    // the skin, so in going up past the last section.
                    let m = (p - centre) * (1.0 / radius);
                    let ruling = UP * cos + m * (sin * sign);
                    let d = across(&s, u, v, side);
                    let [_, d1, d2, d3] = d[..] else {
                        panic!("four derivatives")
                    };
                    assert!(d1.dot(ruling) > 0.0, "{u} {v}: {d1:?}");
                    assert!(
                        d1.cross(ruling).length() < 1e-9 * d1.length(),
                        "{u} {v} {order}: {d1:?} vs {ruling:?}"
                    );
                    if order >= 2 {
                        assert!(d2.length() < 1e-9 * d1.length(), "{u} {v}: {d2:?}");
                    }
                    if order >= 3 {
                        assert!(d3.length() < 1e-9 * d1.length(), "{u} {v}: {d3:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_drafted_end_leaves_along_the_drafted_planes_of_its_lines() {
        // A square of side 20 lofted to one of side 8, 10 above, drafted 10 degrees out at the
        // start with two derivatives fixed: along each side the skin leaves in that side's
        // drafted plane, and at each corner along the line the two planes share.
        let mut cs = vec![square_loop(0.0, 10.0), square_loop(10.0, 4.0)];
        let s = skin_with_end_tangents(
            &mut cs,
            [Some(drafted(10.0, 2)), None],
            3,
            0.0,
            Direction::U,
            None,
            false,
            None,
        )
        .unwrap();
        let (sin, cos) = det::sin_cos(10.0_f64.to_radians());
        let sides = [
            (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, -1.0, 0.0)),
            (Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 0.0, 0.0)),
            (Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)),
            (Vec3::new(0.0, -1.0, 0.0), Vec3::new(-1.0, 0.0, 0.0)),
        ];
        let plane = |i: usize| {
            let (t, m) = sides[i % 4];
            t.cross(UP * cos + m * sin).unitize().unwrap()
        };
        for (i, _) in sides.iter().enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let v0 = 0.25 * i as f64;
            for f in [0.0, 0.1, 0.5, 0.77, 1.0] {
                let v = v0 + 0.25 * f;
                let [_, d1, d2, _] = across(&s, 0.0, v.min(1.0), Side::Right)[..] else {
                    panic!("four derivatives")
                };
                assert!(d1.z > 0.0, "{v}: {d1:?}");
                assert!(
                    d1.dot(plane(i)).abs() < 1e-9 * d1.length(),
                    "side {i} at {v}: {d1:?}"
                );
                if f == 0.0 {
                    // (the corner before this side: in the plane before it too)
                    assert!(
                        d1.dot(plane(i + 3)).abs() < 1e-9 * d1.length(),
                        "corner {i}: {d1:?}"
                    );
                }
                assert!(d2.length() < 1e-9 * d1.length(), "{v}: {d2:?}");
            }
        }
    }

    #[test]
    fn a_drafted_end_is_refused_where_it_is_not_exact() {
        // An open section, a spline piece that is no circle, and a corner on a circle arc.
        let ends = [Some(drafted(5.0, 1)), None];
        let mut open = vec![line(0.0, 0.0), line(4.0, 3.0)];
        assert!(
            skin_with_end_tangents(&mut open, ends, 3, 0.0, Direction::U, None, false, None)
                .is_err()
        );
        let wobbly = |z: f64| {
            let pts = [
                (0.0, 0.0),
                (4.0, -1.0),
                (8.0, 3.0),
                (2.0, 6.0),
                (-3.0, 2.0),
                (0.0, 0.0),
            ]
            .iter()
            .map(|(x, y)| CPoint::new(*x, *y, z, NOW))
            .collect();
            Curve::new(
                pts,
                3,
                vec![0.0, 0.0, 0.0, 0.0, 0.4, 0.6, 1.0, 1.0, 1.0, 1.0],
            )
            .unwrap()
        };
        let mut spline = vec![wobbly(0.0), wobbly(5.0)];
        assert!(
            skin_with_end_tangents(&mut spline, ends, 3, 0.0, Direction::U, None, false, None)
                .is_err()
        );
        // Half a circle closed by its diameter: corners where the arc meets the line.
        let half = |z: f64| {
            let w = std::f64::consts::FRAC_1_SQRT_2;
            let pts = vec![
                CPoint::new(5.0, 0.0, z, 1.0),
                CPoint::new(5.0 * w, 5.0 * w, z * w, w),
                CPoint::new(0.0, 5.0, z, 1.0),
                CPoint::new(-5.0 * w, 5.0 * w, z * w, w),
                CPoint::new(-5.0, 0.0, z, 1.0),
                CPoint::new(0.0, 0.0, z, 1.0),
                CPoint::new(5.0, 0.0, z, 1.0),
            ];
            Curve::new(
                pts,
                2,
                vec![0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 1.0, 1.0, 1.0],
            )
            .unwrap()
        };
        let mut d = vec![half(0.0), half(5.0)];
        let e = skin_with_end_tangents(&mut d, ends, 3, 0.0, Direction::U, None, false, None)
            .unwrap_err();
        assert!(e.to_string().contains("corner"), "{e}");
        // The same half disc square to its plane is lofted.
        let mut d = vec![half(0.0), half(5.0)];
        assert!(skin_with_end_tangents(
            &mut d,
            [Some(drafted(0.0, 1)), None],
            3,
            0.0,
            Direction::U,
            None,
            false,
            None
        )
        .is_ok());
        // A draft past 85 degrees, or not a number, is refused.
        for a in [86.0, f64::NAN] {
            let mut cs = vec![circle(0.0, 0.0, 10.0), circle(0.0, 20.0, 5.0)];
            assert!(skin_with_end_tangents(
                &mut cs,
                [Some(drafted(a, 1)), None],
                3,
                0.0,
                Direction::U,
                None,
                false,
                None
            )
            .is_err());
        }
    }

    /// The skin of `cs` square to its ends, `orders` derivatives fixed at each (0: that end is
    /// free), by the speeds of the curves' points or, as before, of the control points.
    fn square_skin(cs: &[Curve], orders: [usize; 2], by_control_points: bool) -> Surface {
        let ends = orders.map(|order| {
            (order > 0).then_some(EndTangent {
                by_control_points,
                ..square(1.0, order)
            })
        });
        let mut cs = cs.to_vec();
        skin_with_end_tangents(&mut cs, ends, 3, 0.0, Direction::U, None, false, None).unwrap()
    }

    /// The largest turn (its sine) of the skin's normal across a quarter's end of [`circle`]s,
    /// the seam included.
    fn crease(s: &Surface) -> f64 {
        let normal = |u: f64, v: f64, side: Side| {
            let d = s.derivs(u, v, Side::Left, side, false, 1, 1).unwrap();
            d[1][0].cross(d[0][1]).unitize().unwrap()
        };
        let mut most = 0.0_f64;
        for i in 1..=9 {
            let u = f64::from(i) / 10.0;
            for (arrives, leaves) in [(0.25, 0.25), (0.5, 0.5), (0.75, 0.75), (1.0, 0.0)] {
                let (a, b) = (
                    normal(u, arrives, Side::Left),
                    normal(u, leaves, Side::Right),
                );
                most = most.max(a.cross(b).length());
            }
        }
        most
    }

    /// Circles of radius 2 (z = 0) and 4.5 (z = 3) about one axis (#38055). A point of the one
    /// is c = sqrt(2.5^2 + 3^2) = sqrt(15.25) from its partner on the other, all round. With both
    /// ends square the wall is the meridian r = 2 + 2.5 (3 t^2 - 2 t^3),
    /// z = c (t - 3 t^2 + 2 t^3) + 3 (3 t^2 - 2 t^3), turned about the axis: the cubic Hermite
    /// with the derivative (0, c) at both ends. By control points the arcs' middle ones, 2.5
    /// sqrt(2) apart in the plane, left at sqrt(12.5 + 9) = sqrt(21.5).
    #[test]
    fn square_ends_between_coaxial_circles_make_a_surface_of_revolution() {
        let cs = [circle(0.0, 0.0, 2.0), circle(0.0, 3.0, 4.5)];
        let c = det::sqrt(15.25);
        let round = square_skin(&cs, [1, 1], false);
        let before = square_skin(&cs, [1, 1], true);
        for (s, middle) in [(&round, c), (&before, det::sqrt(21.5))] {
            // A cubic Bezier's first leg is a third of its end derivative.
            for (j, speed) in [(0, c), (1, middle), (2, c)] {
                let z = s.cpt(1, j).unwrap().to_euclid().z;
                assert!((z - speed / 3.0).abs() < 1e-12, "{j}: {z}");
            }
        }
        assert!(crease(&before) > 0.03, "{}", crease(&before));
        for i in 0..=8 {
            let t = f64::from(i) / 8.0;
            let rise = t * t * (3.0 - 2.0 * t);
            let (r, z) = (2.0 + 2.5 * rise, c * (t - rise) + 3.0 * rise);
            for j in 0..=16 {
                let v = f64::from(j) / 16.0;
                let p = round.eval(t, v, Side::Left, Side::Left).unwrap();
                let radius = det::sqrt(p.x * p.x + p.y * p.y);
                assert!(
                    (radius - r).abs() < 1e-10 && (p.z - z).abs() < 1e-10,
                    "{t} {v}: {radius} {} for {r} {z}",
                    p.z
                );
            }
        }
        // One square end, and ends that fix more derivatives, take the same speeds: every
        // point round is at the radius and height of the quarter's end, which are those by
        // control points.
        for orders in [[1, 1], [1, 0], [0, 1], [2, 2], [3, 1], [0, 3]] {
            let round = square_skin(&cs, orders, false);
            let before = square_skin(&cs, orders, true);
            assert!(crease(&round) < 1e-10, "{orders:?}: {}", crease(&round));
            for i in 0..=8 {
                let t = f64::from(i) / 8.0;
                let q = before.eval(t, 0.25, Side::Left, Side::Left).unwrap();
                for j in 0..=16 {
                    let v = f64::from(j) / 16.0;
                    let p = round.eval(t, v, Side::Left, Side::Left).unwrap();
                    let radius = det::sqrt(p.x * p.x + p.y * p.y);
                    assert!(
                        (radius - q.y).abs() < 1e-10 && (p.z - q.z).abs() < 1e-10,
                        "{orders:?} {t} {v}: {p:?} for {q:?}"
                    );
                }
            }
        }
    }

    /// Circles off one axis: the points' distances differ round the circle, and the wall is no
    /// surface of revolution, but it runs smoothly over the quarters' ends and the seam, where
    /// it creased by control points. An open arc keeps the speeds of its two ends.
    #[test]
    fn square_ends_between_circles_off_one_axis_leave_no_crease() {
        let cs = [circle(0.0, 0.0, 2.0), circle(1.0, 3.0, 4.5)];
        for orders in [[1, 1], [1, 0], [2, 2]] {
            let (now, before) = (
                square_skin(&cs, orders, false),
                square_skin(&cs, orders, true),
            );
            assert!(crease(&now) < 1e-10, "{orders:?}: {}", crease(&now));
            assert!(crease(&before) > 0.01, "{orders:?}: {}", crease(&before));
        }
        let arcs = [quarter(0.0, 2.0), quarter(3.0, 4.5)];
        let (now, before) = (
            square_skin(&arcs, [1, 1], false),
            square_skin(&arcs, [1, 1], true),
        );
        assert_eq!(now.cpt(1, 0).unwrap(), before.cpt(1, 0).unwrap());
        assert_eq!(now.cpt(1, 2).unwrap(), before.cpt(1, 2).unwrap());
        assert!(now.cpt(1, 1).unwrap().to_euclid().z < before.cpt(1, 1).unwrap().to_euclid().z);
    }

    /// Sections that are not each one circle keep their speeds, bit for bit: ellipses, a circle
    /// beside an ellipse, beside a square and beside a slot of lines and arcs, two such slots,
    /// and squares.
    #[test]
    fn square_ends_off_circles_keep_every_bit() {
        // Half as wide along y: the same knots and weights.
        let ellipse = |z: f64, r: f64| {
            let c = circle(0.0, z, r);
            let half = |p: &CPoint| CPoint::new(p.x, 0.5 * p.y, p.z, p.w);
            Curve::new(c.cpts().iter().map(half).collect(), 2, c.knots().to_vec()).unwrap()
        };
        // The circle's right half moved out by 3 and its left half by -3, joined by lines.
        let slot = |z: f64, r: f64| {
            let c = circle(0.0, z, r);
            let at = |j: usize, x: f64| {
                let p = c.cpts()[j];
                CPoint::new(p.x + x * p.w, p.y, p.z, p.w)
            };
            let across = |y: f64| CPoint::new(0.0, y, z, 1.0);
            let pts = vec![
                at(0, 3.0),
                at(1, 3.0),
                at(2, 3.0),
                across(r),
                at(2, -3.0),
                at(3, -3.0),
                at(4, -3.0),
                at(5, -3.0),
                at(6, -3.0),
                across(-r),
                at(6, 3.0),
                at(7, 3.0),
                at(8, 3.0),
            ];
            let mut knots = vec![0.0; 3];
            for i in 1..6 {
                knots.extend([f64::from(i) / 6.0; 2]);
            }
            knots.extend([1.0; 3]);
            Curve::new(pts, 2, knots).unwrap()
        };
        for cs in [
            [ellipse(0.0, 2.0), ellipse(3.0, 4.5)],
            [circle(0.0, 0.0, 2.0), ellipse(3.0, 4.5)],
            [circle(0.0, 0.0, 2.0), square_loop(3.0, 4.5)],
            [circle(0.0, 0.0, 2.0), slot(3.0, 4.5)],
            [slot(0.0, 2.0), slot(3.0, 4.5)],
            [square_loop(0.0, 2.0), square_loop(3.0, 4.5)],
        ] {
            for orders in [[1, 1], [1, 0], [2, 2]] {
                let (now, before) = (
                    square_skin(&cs, orders, false),
                    square_skin(&cs, orders, true),
                );
                let bits = |s: &Surface| -> Vec<[u64; 4]> {
                    let net = s.cpts();
                    net.iter()
                        .flatten()
                        .map(|p| [p.x, p.y, p.z, p.w].map(f64::to_bits))
                        .collect()
                };
                assert_eq!(bits(&now), bits(&before), "{orders:?}");
            }
        }
    }
}
