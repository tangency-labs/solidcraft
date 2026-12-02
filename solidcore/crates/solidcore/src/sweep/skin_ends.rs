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
//! | Rust                        | Upstream |
//! |-----------------------------|----------|
//! | [`EndTangent`]              | (none)   |
//! | [`skin_with_end_tangents`]  | (none; builds the `der`, `ts` of `N_CreateSkinSrfBoundaryContinuity`) |
//! | [`skinned_surface_with_end_tangents`] | (none; the conversions of `CreateSkinnedSurface`) |
//! | [`SkinEnd`], [`end_tangents_of`] | (none) |
//! | [`Leave`], [`skin_leaving`], [`skinned_surface_leaving`] | (none) |
//! | [`EndAt`], [`EndFrame`], [`loft_end_frames`] | (none) |

use crate::curve::curve::Curve as KCurve;
use crate::error::{sweep::SweepFailure, Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p1::create_nlib_curve;
use crate::nurbs::crv_basic::{cross_bound_deriv_crv_non_rat_srf, Boundary, Curve};
use crate::nurbs::crv_fit::p1::{DataDir, ParamMethod};
use crate::nurbs::crv_fit::p2::{calc_matrix, MatrixEnds};
use crate::nurbs::crv_tool::p2::{make_compatible_knot_tol_mapped, KnotMap};
use crate::nurbs::geom::dist_pt_pt;
use crate::nurbs::knots::{KnotVector, Side};
use crate::nurbs::math::{CPoint, MODEL_TOL, NOW};
use crate::nurbs::srf_adv::p5::{matrix_ends, skin_column, skin_knots};
use crate::nurbs::srf_basic::{Direction, Surface};
use crate::nurbs::srf_fit::interp_params;
use crate::nurbs::srf_tool::p4::remove_knots_constrained;
use crate::sweep::loft_sections::{runs::smooth, GAUSS_8};

const OP: &str = "sweep::skin_ends::skin_with_end_tangents";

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
}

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

/// How a skin of planar sections leaves an end section.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum SkinEnd {
    /// As the interpolation through the sections runs: no condition.
    #[default]
    Free,
    /// Square to the section's plane, towards the side the next section is on, each point
    /// with `weight` times the speed of its straight row to the next section
    /// ([`EndTangent::weight`]).
    Square {
        /// The length of the derivative over the speed of the straight row (above 0).
        weight: f64,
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
        let SkinEnd::Square { weight } = end else {
            return Ok(None);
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
        Ok(Some(EndTangent { direction, weight }))
    };
    let [start, end] = ends;
    Ok([
        one(start, Some(0), Some(1), false)?,
        one(end, last, before_last, true)?,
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
            SkinEnd::Square { .. } => {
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
        maps.as_deref_mut(),
    )?;
    Ok((BSplineSurface::from_gw_nurb(&skin), maps))
}

/// The sections made ready for a skin with end conditions as the skin without them makes
/// them: 3D, rational all or none, compatible (and `maps` composed with where each section's
/// knots went); and their skinning parameters: `params` (one per section, from 0 to 1) or,
/// with `None`, the chord-length parameters of the compatible control points.
fn prepared(
    cur: &mut [Curve],
    params: Option<&[f64]>,
    maps: Option<&mut [Option<KnotMap>]>,
) -> Result<Vec<f64>> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
    for c in cur.iter_mut() {
        if !c.is_3d() {
            c.to_3d();
        }
        if c.is_rational() {
            c.prune_rat(false);
        }
    }
    if cur.iter().any(Curve::is_rational) {
        for c in cur.iter_mut() {
            if !c.is_rational() {
                c.non_rat_to_rat();
            }
        }
    }
    make_compatible_knot_tol_mapped(cur, 0.0, maps)?;
    let ts: Vec<f64> = match params {
        Some(p) if p.len() == cur.len() => p.to_vec(),
        Some(_) => return Err(bad("one skinning parameter for each section")),
        None => {
            let net: Vec<Vec<CPoint>> = cur.iter().map(|c| c.cpts().to_vec()).collect();
            interp_params(&net, ParamMethod::ChordLength, DataDir::U)?
        }
    };
    if ts.len() != cur.len() {
        return Err(bad("one skinning parameter for each section"));
    }
    Ok(ts)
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
/// points, as the skin without end conditions does. With [`Direction::U`] the sections are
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
    maps: Option<&mut [Option<KnotMap>]>,
) -> Result<Surface> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
    let k = cur
        .len()
        .checked_sub(1)
        .filter(|k| *k >= 1)
        .ok_or_else(|| bad("a skin with an end condition needs two sections"))?;
    if dir == Direction::UV {
        return Err(bad("the skinning direction is u or v"));
    }
    let [start, end] = ends;
    if start.is_none() && end.is_none() {
        return Err(bad("no end condition"));
    }
    let leave = |e: Option<EndTangent>| -> Result<Option<(Vec3, f64)>> {
        let Some(e) = e else { return Ok(None) };
        // (written to accept: a NaN weight or direction fails the comparison)
        if !(e.weight > 0.0 && e.weight.is_finite()) {
            return Err(bad("an end condition's weight is a number above 0"));
        }
        let unit = e
            .direction
            .unitize()
            .ok()
            .filter(|u| u.x.is_finite() && u.y.is_finite() && u.z.is_finite())
            .ok_or_else(|| bad("an end condition's direction has no length"))?;
        Ok(Some((unit, e.weight)))
    };
    let (start, end) = (leave(start)?, leave(end)?);
    let ts = prepared(cur, params, maps)?;

    // The derivative field of an end: each control point's own derivative, homogeneous (the
    // section's point moved by it, less the point: the weight does not change across the end).
    let field = |at: usize, beside: usize, (unit, weight): (Vec3, f64), last: bool| {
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
        let mut out = Vec::new();
        for (p, q) in section.cpts().iter().zip(neighbour.cpts()) {
            let speed = dist_pt_pt(p.to_euclid(), q.to_euclid()) / dt;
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
    let f0 = start.map(|e| field(0, 1, e, false)).transpose()?;
    let f1 = end.map(|e| field(k, k - 1, e, true)).transpose()?;
    skin_through_fields(cur, [f0, f1], deg, es, dir, &ts)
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
/// scaled by the strength. Exact on straight pieces with corners alike on either side; on an
/// arc the turn between control points falls short (about 4.5 degrees of 30 on a quarter
/// circle).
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
    let k = cur
        .len()
        .checked_sub(1)
        .filter(|k| *k >= 1)
        .ok_or_else(|| SolidError::invalid_input(OP_LEAVE, "a loft end needs two sections"))?;
    let ts = prepared(cur, params, maps)?;
    let not_today = || SolidError::PortInvariant {
        operation: OP_LEAVE,
        reason: "today's skin is a skin through the compatible sections, in u",
    };
    // Today's derivatives across the first and the last section (both along increasing u).
    let mut d0: Option<Curve> = None;
    let mut d1: Option<Curve> = None;
    cross_bound_deriv_crv_non_rat_srf(natural, Boundary::Left, &mut d0)?;
    cross_bound_deriv_crv_non_rat_srf(natural, Boundary::Right, &mut d1)?;
    let mut fields: [Option<Vec<CPoint>>; 2] = [None, None];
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
            *slot = Some(out);
        }
    }
    skin_through_fields(cur, fields, 3, es, Direction::U, &ts)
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
    let nurb = skin.gw_nurb().ok_or(SolidError::PortInvariant {
        operation: OP_LEAVE,
        reason: "a skin made from its NURB has one",
    })?;
    use crate::offset::construction::sheets::{certify_regular, Regularity};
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

/// Twice the area the closed curve `c` sweeps about `n` (positive counter-clockwise), by the
/// eight-point Gauss rule on each knot span of exact evaluations.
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
        let (mid, half) = (0.5 * (a + b), 0.5 * (b - a));
        for (x, w) in GAUSS_8 {
            let d = c.derivs(mid + half * x, Side::Left, 1).ok()?;
            let (p, dp) = (*d.first()?, *d.get(1)?);
            area += w * half * (p - origin).cross(dp).dot(n);
        }
    }
    area.is_finite().then_some(area)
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
    let mut out = Vec::new();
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
            (a, b) => inside(ll, b.or(a).ok_or_else(off)?),
        };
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

const OP_FRAMES: &str = "sweep::skin_ends::loft_end_frames";

/// A point of a loft's end section as its curves are given to the loft: the curve (its index
/// among that section's curves) and the fraction of that curve's own parameter range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndAt {
    /// The curve, an index among the end section's curves.
    pub curve: usize,
    /// The fraction of the curve's parameter range, in [0, 1].
    pub fraction: f64,
}

/// What a loft with no end condition does at a point of an end section: what a [`Leave`]
/// turns and scales there ([`loft_end_frames`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndFrame {
    /// The point, on the skin.
    pub foot: Vec3,
    /// The unit direction the skin leaves the section in, into the loft: its derivative across
    /// the section (`D0`), negated at the last section, where the derivative points out.
    pub leaving: Vec3,
    /// The derivative's length, per the whole parameter range across the sections.
    pub speed: f64,
    /// The section's unit tangent there, along the skin's parameter along the section.
    pub tangent: Vec3,
    /// The section plane's unit normal towards the loft (the side the skin leaves to, summed
    /// over the section's control points); `None` where the section does not lie in a plane
    /// or the skin leaves along it, where an angle is refused
    /// ([`SweepFailure::LoftEndAngleOffPlane`], [`SweepFailure::LoftEndTurnedFlat`]).
    pub normal: Option<Vec3>,
    /// The section's outward unit normal in its plane there (from the winding about `normal`
    /// for a closed section, `tangent × normal` for an open one); `None` with `normal`.
    pub outward: Option<Vec3>,
}

/// One end of the skin as [`loft_end_frames`] reads it: a face's NURB at the end and the
/// face's range along the section.
struct EndPatch<'a> {
    nurb: &'a Surface,
    v: (f64, f64),
}

/// The frames at `at` of the skin with no end condition through the profiles of `curves`
/// (`curves_in_each_profile` curves each), `degree` across them, `cap_ends` as
/// [`crate::sweep::api_surfaces::create_skin_primitive`] takes them: the skin a [`Leave`]
/// measures against ([`skin_leaving`]). `at[0]` is on the first profile, `at[1]` on the last.
/// The given point is found on the skin's end iso-line (the nearest point, by a sampled
/// golden-section search on each knot span of each side face's NURB there), and the frame is
/// the skin's exact evaluation there.
///
/// # Errors
///
/// `InvalidInput` for fewer than two profiles, a point whose curve is not one of its
/// profile's or whose fraction is not in [0, 1], a point the skin's end does not pass within
/// `MODEL_TOL` (relative to its size) of, and a skin with no derivative along or across the
/// section there; those of the curve evaluations and of the skin.
pub fn loft_end_frames(
    k: &mut Kernel,
    curves_in_each_profile: &[usize],
    curves: &[Option<&KCurve>],
    degree: usize,
    cap_ends: bool,
    at: [EndAt; 2],
) -> Result<[EndFrame; 2]> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP_FRAMES, reason);
    let last = curves_in_each_profile
        .len()
        .checked_sub(1)
        .filter(|l| *l >= 1)
        .ok_or_else(|| bad("a loft needs two sections"))?;
    // Each end's given point, and whether its profile closes.
    let mut given: Vec<(Vec3, bool)> = Vec::new();
    let [first_at, last_at] = at;
    for (profile, place) in [(0, first_at), (last, last_at)] {
        let count = curves_in_each_profile.get(profile).copied().unwrap_or(0);
        let first = curves_in_each_profile
            .iter()
            .take(profile)
            .try_fold(0usize, |a, n| a.checked_add(*n))
            .ok_or_else(|| bad("too many profile curves"))?;
        if place.curve >= count || !(0.0..=1.0).contains(&place.fraction) {
            return Err(bad("a loft end's point is not on its section"));
        }
        let curve = |i: usize| -> Result<&KCurve> {
            curves
                .get(first + i)
                .copied()
                .flatten()
                .ok_or_else(|| bad("a loft end's point is not on its section"))
        };
        let on = curve(place.curve)?;
        let foot = on.evaluate_point(k, on.natural_interval().evaluate(place.fraction))?;
        let (head, tail) = (curve(0)?, curve(count - 1)?);
        let start = head.evaluate_point(k, head.natural_interval().min())?;
        let end = tail.evaluate_point(k, tail.natural_interval().max())?;
        given.push((
            foot,
            (start - end).length() <= MODEL_TOL.max(1e-9 * start.length()),
        ));
    }
    // The skin of matched sections, as a leave conditions it: starts kept.
    let skin = crate::sweep::api_surfaces::create_skin_primitive_with_ends(
        k,
        curves_in_each_profile,
        curves,
        degree,
        cap_ends,
        [SkinEnd::Free; 2],
        true,
    )?;
    let kernel: &Kernel = k;
    // The side faces' domains, and the skin's range across the sections.
    let mut faces = Vec::new();
    let (mut u_min, mut u_max) = (f64::INFINITY, f64::NEG_INFINITY);
    for &f in &skin.side_faces {
        let domain = crate::topology::face::p2::uv_domain(&skin.brep, f)?;
        u_min = u_min.min(domain.min().x);
        u_max = u_max.max(domain.max().x);
        let Some(surface) = crate::topology::face::p2::surface(&skin.brep, f)? else {
            continue;
        };
        let kind = surface.kind_with_nurb(kernel)?;
        if let crate::surface::surface::SurfaceKind::BSpline(b) = kind {
            if let Some(nurb) = b.gw_nurb() {
                faces.push((domain, nurb));
            }
        }
    }
    let range = u_max - u_min;
    if !(range > 0.0 && range.is_finite()) {
        return Err(bad("the loft has no range across its sections"));
    }
    let mut out = Vec::new();
    for (end, &(foot, closed)) in given.iter().enumerate() {
        let (u, side, sign) = if end == 0 {
            (u_min, Side::Left, 1.0)
        } else {
            (u_max, Side::Right, -1.0)
        };
        let patches: Vec<EndPatch> = faces
            .iter()
            .filter(|(d, _)| {
                let edge = if end == 0 { d.min().x } else { d.max().x };
                (edge - u).abs() <= crate::math::EFF_ZERO_SQRT
            })
            .map(|(d, nurb)| EndPatch {
                nurb,
                v: (d.min().y, d.max().y),
            })
            .collect();
        out.push(end_frame(&patches, u, side, sign, foot, closed, range)?);
    }
    match <[EndFrame; 2]>::try_from(out) {
        Ok(frames) => Ok(frames),
        Err(_) => Err(bad("a loft has two ends")),
    }
}

/// The parameter along the section of the point of `nurb`'s iso-line at `u` (from `side`)
/// nearest `p` within `v`, and how far it is: the nearest of nine points on each knot span,
/// then a golden-section search beside it.
fn nearest_on_end(
    nurb: &Surface,
    u: f64,
    side: Side,
    v: (f64, f64),
    p: Vec3,
) -> Option<(f64, f64)> {
    let gap = |t: f64| -> f64 {
        nurb.eval(u, t, side, Side::Left)
            .map_or(f64::INFINITY, |q| (q - p).length())
    };
    let mut breaks = vec![v.0];
    breaks.extend(
        nurb.v_knots()
            .iter()
            .copied()
            .filter(|t| *t > v.0 && *t < v.1),
    );
    breaks.push(v.1);
    breaks.dedup();
    let mut best: Option<(f64, f64, f64)> = None;
    for pair in breaks.windows(2) {
        let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        let step = (b - a) / 8.0;
        for i in 0..=8 {
            let t = a + step * f64::from(i);
            let d = gap(t);
            if best.is_none_or(|x| d < x.1) {
                best = Some((t, d, step));
            }
        }
    }
    let (t, _, step) = best?;
    let (mut lo, mut hi) = ((t - step).max(v.0), (t + step).min(v.1));
    let g = 0.5 * (5f64.sqrt() - 1.0);
    for _ in 0..80 {
        let (x, y) = (hi - g * (hi - lo), lo + g * (hi - lo));
        if gap(x) < gap(y) {
            hi = y;
        } else {
            lo = x;
        }
    }
    let t = 0.5 * (lo + hi);
    let d = gap(t);
    d.is_finite().then_some((t, d))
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

/// The frame at the end `u` of the skin (its end patches `patches`, read from `side`; `sign`
/// 1 at the first section and -1 at the last) at its point nearest `foot`, `closed` whether
/// the section closes, `range` the skin's parameter range across the sections.
fn end_frame(
    patches: &[EndPatch],
    u: f64,
    side: Side,
    sign: f64,
    foot: Vec3,
    closed: bool,
    range: f64,
) -> Result<EndFrame> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP_FRAMES, reason);
    let mut best: Option<(usize, f64, f64)> = None;
    for (i, patch) in patches.iter().enumerate() {
        if let Some((v, d)) = nearest_on_end(patch.nurb, u, side, patch.v, foot) {
            if best.is_none_or(|b| d < b.2) {
                best = Some((i, v, d));
            }
        }
    }
    let (i, v, d) = best.ok_or_else(|| bad("a loft end's point is not on its section"))?;
    let tolerance = MODEL_TOL.max(1e-9 * foot.length());
    if d.is_nan() || d > tolerance {
        return Err(bad("a loft end's point is not on its section"));
    }
    let patch = patches
        .get(i)
        .ok_or_else(|| bad("a loft end's point is not on its section"))?;
    let v_last = patch.nurb.v_knots().last().copied().unwrap_or(v);
    let v_side = if v >= v_last { Side::Right } else { Side::Left };
    let sd = patch.nurb.derivs(u, v, side, v_side, false, 1, 1)?;
    let at = |i: usize, j: usize| sd.get(i).and_then(|r| r.get(j)).copied();
    let (Some(point), Some(across), Some(along)) = (at(0, 0), at(1, 0), at(0, 1)) else {
        return Err(bad("the loft has no derivative at an end's point"));
    };
    let (speed, leaving) = (across * sign)
        .length_and_unit()
        .ok_or_else(|| bad("the loft has no derivative across an end's section"))?;
    let tangent = along
        .unitize()
        .map_err(|_| bad("the loft has no derivative along an end's section"))?;
    // The section's plane and the side the skin leaves to, from the end rows of the patches'
    // control nets: today's derivative across the section at each control point, as the
    // angle rule reads it.
    let mut points = Vec::new();
    let mut leaves = Vec::new();
    for patch in patches {
        let n = patch.nurb.n();
        let knots = patch.nurb.u_knots();
        let (u0, un) = knots
            .first()
            .zip(knots.last())
            .map_or((u, u), |(a, b)| (*a, *b));
        let (edge, next) = if (u - u0).abs() <= (u - un).abs() {
            (0, 1)
        } else {
            (n, n.saturating_sub(1))
        };
        let (Ok(row), Ok(beside)) = (patch.nurb.row(edge), patch.nurb.row(next)) else {
            continue;
        };
        for (p, q) in row.iter().zip(beside) {
            let (at, w) = (p.to_euclid(), if p.w == NOW { 1.0 } else { p.w });
            // Into the loft: from the end row to the row beside it.
            let l = CPoint::diff(*q, *p);
            let l3 = Vec3::new(l.x, l.y, l.z);
            points.push(at);
            leaves.push(if l.w == NOW {
                l3
            } else {
                (l3 - at * l.w) * (1.0 / w)
            });
        }
    }
    // Twice the area the section sweeps about a normal, along the skin's parameter.
    let swept = |n: Vec3| -> Option<f64> {
        let mut area = 0.0;
        let origin = points.first().copied().unwrap_or(point);
        for patch in patches {
            let (v0, v1) = patch.v;
            let mut knots = vec![v0];
            knots.extend(
                patch
                    .nurb
                    .v_knots()
                    .iter()
                    .copied()
                    .filter(|t| *t > v0 && *t < v1),
            );
            knots.push(v1);
            for pair in knots.windows(2) {
                let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
                    continue;
                };
                if a.is_nan() || b.is_nan() || b <= a {
                    continue;
                }
                let (mid, half) = (0.5 * (a + b), 0.5 * (b - a));
                for (x, w) in GAUSS_8 {
                    let t = mid + half * x;
                    let d = patch
                        .nurb
                        .derivs(u, t, side, Side::Left, false, 0, 1)
                        .ok()?;
                    let row = d.first()?;
                    let (q, dq) = (*row.first()?, *row.get(1)?);
                    area += w * half * (q - origin).cross(dq).dot(n);
                }
            }
        }
        area.is_finite().then_some(area)
    };
    let frame = AngleFrame::of(&points, &leaves, closed, swept).ok();
    Ok(EndFrame {
        foot: point,
        leaving,
        speed: speed * range,
        tangent,
        normal: frame.as_ref().map(|f| f.n),
        outward: frame
            .as_ref()
            .and_then(|f| f.outward(tangent).unitize().ok()),
    })
}

/// Why an end section has no frame for an angle ([`AngleFrame::of`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FrameFailure {
    /// Its control points do not lie in one plane (within `MODEL_TOL`), or a closed section
    /// sweeps no area about its normal.
    OffPlane,
    /// Today's skin leaves along the plane, on the whole: no side towards the loft.
    Flat,
}

/// The frame an end's angle turns in, one for the build ([`turned_field`]) and the handles
/// ([`end_frame`]): the section plane's unit normal towards the loft and the section's winding
/// about it.
#[derive(Debug, Clone, Copy)]
struct AngleFrame {
    /// The plane's unit normal on the side today's skin leaves to.
    n: Vec3,
    /// Whether the section winds counter-clockwise about `n` (an open section counts as one).
    counter: bool,
}

impl AngleFrame {
    /// The frame of an end section from its control points `points` (in the plane of
    /// [`plane_of`]), today's leaving derivative at each, into the loft (`leaves`, summed for the
    /// side), whether it closes, and `winding`, twice the area it sweeps about a normal.
    fn of(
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
    fn outward(&self, t: Vec3) -> Vec3 {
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

    fn tangent(weight: f64) -> EndTangent {
        EndTangent {
            direction: UP,
            weight,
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
        let s = skin_with_end_tangents(&mut cs, ends, 3, 0.0, Direction::U, None, None).unwrap();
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

    #[test]
    fn v_curves_skin_the_same_surface_with_u_and_v_swapped() {
        let build = |dir| {
            let mut cs = vec![line(0.0, 0.0), line(4.0, 3.0), line(9.0, 1.0)];
            let ends = [Some(tangent(1.1)), Some(tangent(0.6))];
            skin_with_end_tangents(&mut cs, ends, 3, 0.0, dir, None, None).unwrap()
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
        let square = SkinEnd::Square { weight: 1.5 };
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
        let square = [SkinEnd::Square { weight: 1.0 }, SkinEnd::Free];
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
            }),
            None,
        ];
        let e = skin_with_end_tangents(&mut cs, ends, 3, 0.0, Direction::U, Some(&ts), None)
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
            skin_with_end_tangents(&mut cs(), ends, 3, 0.0, dir, params, None)
        };
        let t = |direction, weight| Some(EndTangent { direction, weight });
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
        assert!(skin_with_end_tangents(one, ends, 3, 0.0, Direction::U, None, None).is_err());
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
            let (s, _) =
                skinned_surface_leaving(&cs, &today, [Leave::default(); 2], 0.0, None, false)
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
        let s = skin_leaving(&mut cs.clone(), &today, leaves, 0.0, None, None).unwrap();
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
        let s = skin_leaving(&mut cs.clone(), &today, leaves, 0.0, None, None).unwrap();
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
}
