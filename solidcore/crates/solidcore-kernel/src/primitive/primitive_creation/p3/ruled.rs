//! Ruled surfaces marrying offset curves to their generating curves.
//!
//! Upstream: `source/SMLib/src/SmPrimitiveCreation.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`ruled_surface_from_offset`] | `sm_CreateRuledSurfaceFromOffsetCurve` |
//!
//! Deviations: the offset map is explicit, as in `CompositeCurve`'s offset output.
//! Mutated offset/generator curves and marriage flags survive errors. The returned
//! map is the surface attribute; callers attach it using their attribute store.
//! No recursion. Invalid indices return errors instead of upstream undefined reads.
//! WR-402: when the two links of a corner meet at both ends (a two-curve loop), the
//! pivot is the joint nearest the corner's offset curve, not `sm_FindPivotPoint`'s
//! first coincident pair.
//!
//! Pivot endpoint failures propagate through both pivot policies instead of using
//! undefined points (#483).
//!
//! The degree reduction, the curve transforms and evaluations and `MatchWeights` pass
//! their statuses on, as the fork does (WR-662, tangency-labs/smlib c8f6a31); upstream
//! drops them.
//!
//! The offset's degree reduction is kept only where it keeps the curve's tangents
//! ([`reduce_keeping_tangents`], #25333): upstream reduces it as far as the tolerance lets,
//! which turns the fit's smooth joints and its end tangents into kinks. Where it is not
//! kept, the offset and its generator are ruled as two cubics on one knot vector
//! ([`shared_rails`]).
//!
//! [`ruled_wall_from_offset`] also returns the generator as it came where the wall's rail is
//! that curve refined ([`RuledWall::rim`], #26829), for the wall's edge on the profile plane.
//!

use crate::curve::composite_curve::OffsetMapAttribute;
use crate::curve::curve::Curve;
use crate::error::primitive::PrimitiveFailure;
use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::geom_utility::p1::circle_from_3_points;
use crate::kernel::Kernel;
use crate::math::{Vec3, EFF_ZERO};
use crate::nurbs::b_spline_curve::p1::{BSplineCurve, BSplineCurveForm};
use crate::nurbs::b_spline_surface::p1::{BSplineSurface, SurfParamType};
use crate::nurbs::crv_basic::Curve as Nurb;
use crate::nurbs::crv_fit::p3::{interp_knots_and_tangents, EndTangents, VectorKind};
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::primitive::primitive_creation::p1::find_pivot_point;

const OP: &str = "primitive::primitive_creation::p3::ruled_surface_from_offset";

/// An index of the caller's offset map outside the `len` curves it must stay under
/// ([`PrimitiveFailure::OffsetMapIndexOutOfRange`]).
#[track_caller]
fn out_of_range(index: u64, len: usize) -> SolidError {
    SolidError::primitive(
        OP,
        PrimitiveFailure::OffsetMapIndexOutOfRange { index, len },
    )
}

/// Tolerances and placement for an offset ruled surface.
#[derive(Debug, Clone, Copy)]
pub struct OffsetRuleOptions {
    /// B-rep tolerance, also used in degree reduction and sliver rejection.
    pub tolerance: f64,
    /// Tighter tolerance for pivot selection and knot compatibility.
    pub same_point_tolerance: f64,
    /// Signed offset distance (used to stop a cone at its apex).
    pub offset: f64,
    /// Final placement of the offset curve.
    pub movement: Axis2Placement,
    /// Surface-intersection fallback, rather than the offset-curve method.
    pub surface_intersection: bool,
}

/// Build a ruled surface, retaining the modified offset and generator curves.
/// `generators` are the composite's parent curves; `intervals` are the original
/// input array's first two domains (upstream intentionally uses those domains).
/// `unmarried` records whether each original generator remains unused.
/// A missing map returns `SM_ERR` after reducing the offset's degree.
pub fn ruled_surface_from_offset(
    k: &Kernel,
    offset_curve: &mut BSplineCurve,
    map: Option<OffsetMapAttribute>,
    generators: &mut [BSplineCurve],
    intervals: [crate::geom::extent1d::Extent1d; 2],
    first_input_rational: bool,
    unmarried: &mut [bool],
    missing_faces: &mut bool,
    options: OffsetRuleOptions,
) -> Result<(BSplineSurface, Option<OffsetMapAttribute>)> {
    ruled_wall_from_offset(
        k,
        offset_curve,
        map,
        generators,
        intervals,
        first_input_rational,
        unmarried,
        missing_faces,
        options,
    )
    .map(|wall| (wall.surface, wall.map))
}

/// A ruled wall of [`ruled_wall_from_offset`].
pub(crate) struct RuledWall {
    /// The ruled surface, the offset at its minimum `u`, the generator at its maximum.
    pub surface: BSplineSurface,
    /// The offset map, for the surface intersection method.
    pub map: Option<OffsetMapAttribute>,
    /// The generator as it came, where the surface's rail at its maximum `u` is that curve
    /// only refined (knots inserted, degree raised) onto the offset's knots
    /// ([`is_refinement`]): the same curve at the same parameters, with the profile's own
    /// spans (SolidCraft change, #26829).
    pub rim: Option<BSplineCurve>,
}

/// [`ruled_surface_from_offset`], also returning the generator's own curve for the wall's
/// edge on the profile plane ([`RuledWall::rim`]). A ruled surface needs its two rails on one
/// knot vector, so the generator's rail takes the offset's knots: a conic quarter of an
/// ellipse drafted by 5 degrees comes out as 120 rational cubic spans (#26829). As the wall's
/// edge, that rail is what the profile plane's cap and a sketch on it get, and every later
/// operation on the edge works through its spans; the generator is the same curve with its
/// own spans. Where the rails were refitted ([`shared_rails`]) the rail is not the generator,
/// and none is returned.
pub(crate) fn ruled_wall_from_offset(
    k: &Kernel,
    offset_curve: &mut BSplineCurve,
    map: Option<OffsetMapAttribute>,
    generators: &mut [BSplineCurve],
    intervals: [crate::geom::extent1d::Extent1d; 2],
    first_input_rational: bool,
    unmarried: &mut [bool],
    missing_faces: &mut bool,
    options: OffsetRuleOptions,
) -> Result<RuledWall> {
    // fork c8f6a31 (WR-662): the statuses below are passed on (`SER`).
    let refused = reduce_keeping_tangents(offset_curve, options.tolerance)?;
    let map = map.ok_or_else(|| SolidError::primitive(OP, PrimitiveFailure::OffsetMapMissing))?;
    let index =
        usize::try_from(map.curve).map_err(|_| out_of_range(map.curve, generators.len()))?;
    if !options.surface_intersection
        && !map.corner_offset
        && !unmarried
            .get(index)
            .copied()
            .ok_or_else(|| out_of_range(map.curve, unmarried.len()))?
    {
        *missing_faces = true;
    }
    let source = generators
        .get(index)
        .ok_or_else(|| out_of_range(map.curve, generators.len()))?;
    let mut second = source.clone();
    let mut first = offset_curve.clone();
    let mut first_is_offset = true;
    let mut second_is_generator = true;
    if map.corner_offset {
        let other = usize::try_from(map.other_curve)
            .map_err(|_| out_of_range(map.other_curve, generators.len()))?;
        let other = generators
            .get(other)
            .ok_or_else(|| out_of_range(map.other_curve, generators.len()))?;
        let pivot = pivot_nearest_corner(source, other, options.same_point_tolerance, &first)?;
        second = BSplineCurve::create_point_curve(pivot)?;
        second_is_generator = false;
        first.transform(&options.movement, None)?;
    } else {
        if source.form() == BSplineCurveForm::CircularArc {
            let interval = source.natural_interval();
            let oi = first.natural_interval();
            let start = source.evaluate_point(interval.min())?;
            let end = source.evaluate_point(interval.max())?;
            let offset_start = first.evaluate_point(oi.min())?;
            if start.distance_squared(offset_start) > end.distance_squared(offset_start) {
                let mid = source.evaluate_point(interval.mid())?;
                // The upstream ignores this status. Undefined circle outputs on
                // a failed three-point construction cannot safely form a NURB.
                let circle = circle_from_3_points(start, mid, end, 3, false)?;
                first = BSplineCurve::create_point_curve(circle.center)?;
                first_is_offset = false;
                let origin = options.movement.origin();
                let origin = Vec3::new(
                    circle.radius / options.offset * origin.x,
                    circle.radius / options.offset * origin.y,
                    circle.radius / options.offset * origin.z,
                );
                let movement = Axis2Placement::new(
                    origin,
                    options.movement.x_axis(),
                    options.movement.y_axis(),
                );
                first.transform(&movement, None)?;
            } else {
                first.transform(&options.movement, None)?;
            }
        } else {
            first.transform(&options.movement, None)?;
        }
        let len = unmarried.len();
        *unmarried
            .get_mut(index)
            .ok_or_else(|| out_of_range(map.curve, len))? = false;
    }
    // SolidCraft change (#25333): an offset whose reduction is not kept is ruled with its
    // generator as two cubics on one knot vector
    let mut rim = second_is_generator.then(|| second.clone());
    if refused && first_is_offset && second_is_generator {
        if let Some((rail, generator)) =
            shared_rails(&first, &second, RAIL_TOLERANCE * options.tolerance)?
        {
            first = rail;
            second = generator;
            rim = None;
        }
    }
    // Transform precedes the missing-face early return upstream.
    if first_is_offset {
        *offset_curve = first.clone();
    }
    if *missing_faces && !options.surface_intersection {
        return Err(SolidError::primitive(
            OP,
            PrimitiveFailure::OffsetFacesMissing,
        ));
    }
    let [domain0, domain1] = intervals;
    let length0 = Curve::from(first.clone())
        .approximate_length(k, &domain0, 3, false)?
        .0;
    let minimum = 2.0 * options.tolerance;
    if length0 < minimum {
        let length1 = Curve::from(second.clone())
            .approximate_length(k, &domain1, 3, false)?
            .0;
        if length1 < minimum {
            return Err(SolidError::primitive(
                OP,
                PrimitiveFailure::RuledSidesTooShort {
                    lengths: [length0, length1],
                    minimum,
                },
            ));
        }
    }
    let mut rules = [first, second];
    let compatible = BSplineCurve::make_curves_compatible(&mut rules, options.same_point_tolerance);
    // Compatibility mutates both originals even when it fails.
    if let Some(first) = rules.first().filter(|_| first_is_offset) {
        *offset_curve = first.clone();
    }
    if let (Some(second), Some(target)) = (
        rules.get(1).filter(|_| second_is_generator),
        generators.get_mut(index),
    ) {
        *target = second.clone();
    }
    compatible?;
    let [first, second] = &mut rules;
    if map.corner_offset && first_input_rational {
        if first.is_degenerate(k, EFF_ZERO, None)? {
            first.match_weights(second)?;
        } else if second.is_degenerate(k, EFF_ZERO, None)? {
            second.match_weights(first)?;
        }
    }
    if first_is_offset {
        *offset_curve = first.clone();
    }
    // SolidCraft change (#26829): the generator kept for the wall's edge only where its rail is
    // that curve refined
    // (a check that fails to run keeps the rail, as before)
    let rim = rim.filter(|rim| {
        matches!(
            is_refinement(rim, second, RAIL_TOLERANCE * options.tolerance),
            Ok(true)
        )
    });
    let surface = BSplineSurface::create_ruled_surface(first, second, SurfParamType::U)?;
    Ok(RuledWall {
        surface,
        map: options.surface_intersection.then_some(map),
        rim,
    })
}

/// Whether `rail` is `curve` refined (`MakeCurvesCompatible` raised its degree and inserted
/// the offset's knots) and nothing else, so the same curve at the same parameters: `curve` is
/// raised to `rail`'s degree and refined onto `rail`'s knot vector here, and the two control
/// nets, now on one basis, bound the distance between the curves ([`net_distance`]) within
/// `tolerance`. A rail whose knots compatibility moved (merged, or reparameterized to a
/// common interval) fails the knot or interval comparison or the bound.
///
/// # Errors
///
/// Those of the knot queries, the degree elevation and the knot insertion.
fn is_refinement(curve: &BSplineCurve, rail: &BSplineCurve, tolerance: f64) -> Result<bool> {
    let degree = rail.degree()?;
    if curve.natural_interval() != rail.natural_interval() || curve.degree()? > degree {
        return Ok(false);
    }
    let mut refined = curve.clone();
    refined.degree_elevate(degree)?;
    let (have, have_multiplicity) = refined.knots(None)?;
    let (want, want_multiplicity) = rail.knots(None)?;
    if have.iter().any(|t| !want.contains(t)) {
        return Ok(false);
    }
    let mut insert = Vec::new();
    for (t, &wanted) in want.iter().zip(&want_multiplicity) {
        let had = have
            .iter()
            .zip(&have_multiplicity)
            .find_map(|(h, &m)| (h == t).then_some(m))
            .unwrap_or(0);
        let Some(more) = wanted.checked_sub(had) else {
            return Ok(false);
        };
        insert.extend(core::iter::repeat_n(*t, more));
    }
    refined.insert_knots(&insert)?;
    Ok(
        net_distance(refined.control_points()?, rail.control_points()?)
            .is_some_and(|d| d <= tolerance),
    )
}

/// A bound on the distance between two curves on one B-spline basis with the homogeneous
/// control nets `a` and `b`; `None` when the nets differ in length or a weight is not
/// positive. With `C = A / W` and `D = B / V` (homogeneous sums over basis functions that are
/// non-negative and sum to one), `C - D = (A - B) / W + D (V - W) / W`, so
/// `|C - D| <= (max |a_i - b_i| + max |d_j| max |w_i - v_i|) / min w_i`, `d_j` the Euclidean
/// points of `b`. Both nets are taken relative to `b`'s first point, so the bound does not
/// grow with the distance from the origin.
fn net_distance(a: &[CPoint], b: &[CPoint]) -> Option<f64> {
    if a.len() != b.len() {
        return None;
    }
    // a homogeneous point and its weight (a non-rational point has weight 1)
    let split = |p: &CPoint| {
        let z = if p.z == NOZ { 0.0 } else { p.z };
        let w = if p.w == NOW { 1.0 } else { p.w };
        (w > 0.0).then(|| (Vec3::new(p.x, p.y, z), w))
    };
    let (first, w0) = split(b.first()?)?;
    let origin = first / w0;
    let (mut points, mut weights, mut reach, mut least) = (0.0_f64, 0.0_f64, 0.0_f64, f64::MAX);
    for (p, q) in a.iter().zip(b) {
        let (p, w) = split(p)?;
        let (q, v) = split(q)?;
        let (p, q) = (p - origin * w, q - origin * v);
        points = points.max((p - q).length());
        weights = weights.max((w - v).abs());
        reach = reach.max((q / v).length());
        least = least.min(w);
    }
    Some((points + reach * weights) / least)
}

/// The largest sine of the angle a degree reduction may add to the turn of the offset's
/// tangent at a joint or change its end tangents by ([`reduce_keeping_tangents`]). Rounding
/// in the reduction of a curve that is exactly of a lower degree (a line's offset, fitted as
/// a cubic) stays orders of magnitude below it. A wall that is shelled or offset by `d` opens
/// a kink of sine `s` into a gap of about `d s`; the offsetter proves a joint smooth only to
/// within half its tolerance, about 1e-7 at a wall of millimetres, so `1e-10` leaves a factor
/// of a thousand.
const REDUCED_TURN: f64 = 1e-10;

/// The offset `curve` reduced in degree as far as `tol` lets (`DegreeReduction` with
/// `max_reduce`), unless the reduction bends its tangents (SolidCraft change, #25333); returns
/// whether a reduction was refused so. The offset is a piecewise cubic Hermite fit of the exact
/// offset, tangent continuous at its joints and with the exact end tangents, and the exact
/// offset of a tangent-continuous closed profile is tangent continuous across its seam. The
/// reduction (NLib's, piece by piece, then knot removal within `tol`) keeps neither: its joints
/// are only `C0` and its end tangents move, by about 1.5e-4 rad on a drafted ellipse. The wall
/// ruled from it is then creased at each joint and, closed round the profile, at its seam, and
/// the shell's offset of that wall cannot be built (#25333). So the reduction is kept only
/// when, at each of its joints, its tangent turns by no more than the unreduced curve's does
/// there, and its end tangents are the unreduced curve's, each within [`REDUCED_TURN`];
/// otherwise the curve stays as it was.
///
/// # Errors
///
/// Those of the reduction and of the evaluations.
fn reduce_keeping_tangents(curve: &mut BSplineCurve, tol: f64) -> Result<bool> {
    let unreduced = curve.clone();
    curve.degree_reduction(tol, true)?;
    if curve.degree()? < unreduced.degree()? && !keeps_tangents(&unreduced, curve)? {
        *curve = unreduced;
        return Ok(true);
    }
    Ok(false)
}

/// The sine of the angle between `a` and `b` (`2` for opposite or zero vectors, more than any
/// sine).
fn turn(a: Vec3, b: Vec3) -> f64 {
    let lengths = a.length() * b.length();
    if lengths.is_nan() || lengths <= 0.0 || a.dot(b) <= 0.0 {
        return 2.0;
    }
    a.cross(b).length() / lengths
}

/// The first derivative of `curve` at `t`, from the left (`from_left`) or the right.
fn derivative(curve: &BSplineCurve, t: f64, from_left: bool) -> Result<Vec3> {
    let pv = curve.evaluate(t, 1, from_left, false)?;
    Ok(pv.get(1).copied().unwrap_or(Vec3::ZERO))
}

/// Whether `reduced`, the degree reduction of `unreduced`, keeps its tangents: their end
/// tangents agree, and at every interior knot of `reduced` where it is only `C0` (a knot of
/// multiplicity its degree or more) its tangent turns by no more than the unreduced curve's,
/// each within [`REDUCED_TURN`].
fn keeps_tangents(unreduced: &BSplineCurve, reduced: &BSplineCurve) -> Result<bool> {
    let interval = unreduced.natural_interval();
    for (t, from_left) in [(interval.min(), false), (interval.max(), true)] {
        let before = derivative(unreduced, t, from_left)?;
        let after = derivative(reduced, t, from_left)?;
        if turn(before, after) > REDUCED_TURN {
            return Ok(false);
        }
    }
    let degree = reduced.degree()?;
    let (knots, multiplicities) = reduced.knots(None)?;
    let last = knots.len().saturating_sub(1);
    for (i, (&t, &m)) in knots.iter().zip(&multiplicities).enumerate() {
        if i == 0 || i == last || m < degree {
            continue;
        }
        let was = turn(
            derivative(unreduced, t, true)?,
            derivative(unreduced, t, false)?,
        );
        let is = turn(
            derivative(reduced, t, true)?,
            derivative(reduced, t, false)?,
        );
        if is > was + REDUCED_TURN {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The part of the B-rep's tolerance the rails of [`shared_rails`] may lie from their
/// sources: a tenth, so the wall's edges stay well within the tolerance of the caps' curves
/// they are stitched to.
const RAIL_TOLERANCE: f64 = 0.1;

/// The most spans [`shared_rails`] gives a rail in one span of the generator.
const MAX_RAIL_SPANS: usize = 1024;

/// The points inside each span of a rail at which [`rail`] measures it against its source.
const RAIL_SAMPLES: usize = 7;

/// The offset `offset` (its unreduced fit) and its generator `generator`, both over the
/// generator's interval, refitted as polynomial cubics on one knot vector and within `tol` of
/// them at equal parameters (SolidCraft change, #25333); `None` where the intervals differ or
/// no such fit is found within [`MAX_RAIL_SPANS`] spans per span of the generator.
///
/// The unreduced offset is a Hermite fit with a knot of multiplicity two at each of its many
/// joints (1489 control points for a drafted ellipse at the taper's fit tolerance), and the
/// generator its own spline, rational for a conic. The wall ruled from them takes the union of
/// their knots and the generator's weights: thousands of patches, rational, each joint only
/// `C1`, which the shell offsets and proves about sixty times slower than the same wall as a
/// polynomial spline with single knots (#25333). Each rail here is the cubic through its source
/// at the same parameters, piece by piece over the spans of the generator (where both sources
/// are smooth: the exact offset's parametric speed jumps where the generator's curvature
/// does), each piece with its source's one-sided end derivatives, so the rails keep their
/// sources' tangents at the generator's knots and at their ends, a closed profile's seam among
/// them; the pieces are `C2` inside. The parameters are the generator's, so each ruling still
/// joins a point of the generator to its offset. The pieces start at one span each and double
/// until both rails are within `tol` at [`RAIL_SAMPLES`] points inside each span.
///
/// # Errors
///
/// Those of the evaluations.
fn shared_rails(
    offset: &BSplineCurve,
    generator: &BSplineCurve,
    tol: f64,
) -> Result<Option<(BSplineCurve, BSplineCurve)>> {
    let interval = generator.natural_interval();
    let along = offset.natural_interval();
    if along.min() != interval.min() || along.max() != interval.max() {
        return Ok(None);
    }
    let (breaks, _) = generator.knots(None)?;
    let mut spans = 1;
    while spans <= MAX_RAIL_SPANS {
        if let (Some((o, eo)), Some((g, eg))) = (
            rail(offset, &breaks, spans)?,
            rail(generator, &breaks, spans)?,
        ) {
            if eo <= tol && eg <= tol {
                return Ok(Some((o, g)));
            }
        }
        spans *= 2;
    }
    Ok(None)
}

/// The cubic through `source` at `spans + 1` evenly spaced parameters in each span between
/// consecutive `breaks`, with `source`'s one-sided first derivatives at the span's ends, the
/// pieces joined at the breaks (knots of multiplicity three), and its largest distance from
/// `source` at equal parameters, at [`RAIL_SAMPLES`] points inside each of its spans; `None`
/// where a piece cannot be interpolated or its knots do not run over its span.
///
/// # Errors
///
/// Those of the evaluations and of the joined curve's construction.
fn rail(
    source: &BSplineCurve,
    breaks: &[f64],
    spans: usize,
) -> Result<Option<(BSplineCurve, f64)>> {
    const DEGREE: usize = 3;
    let mut points = Vec::new();
    let mut knots = Vec::new();
    let mut error: f64 = 0.0;
    for (i, span) in breaks.windows(2).enumerate() {
        let (Some(&a), Some(&b)) = (span.first(), span.get(1)) else {
            continue;
        };
        let params: Vec<f64> = (0..=spans)
            .map(|j| {
                if j == spans {
                    b
                } else {
                    a + (b - a) * (j as f64 / spans as f64)
                }
            })
            .collect();
        let through = params
            .iter()
            .map(|&t| source.evaluate_point(t))
            .collect::<Result<Vec<_>>>()?;
        let mut start = derivative(source, a, false)?;
        let mut end = derivative(source, b, true)?;
        let mut piece_knots = None;
        let Ok(piece) = interp_knots_and_tangents(
            &through,
            Some(&params),
            EndTangents::Both(&mut start, &mut end),
            VectorKind::Derivative,
            &mut piece_knots,
            1.0,
            DEGREE,
        ) else {
            return Ok(None);
        };
        let (pw, u) = (piece.cpts(), piece.knots());
        if u.first() != Some(&a) || u.last() != Some(&b) || u.len() < 2 * (DEGREE + 1) {
            return Ok(None);
        }
        let fit = BSplineCurve::from_gw_nurb(3, &piece);
        for w in params.windows(2) {
            let (Some(&t0), Some(&t1)) = (w.first(), w.get(1)) else {
                continue;
            };
            for k in 1..=RAIL_SAMPLES {
                let t = t0 + (t1 - t0) * (k as f64 / (RAIL_SAMPLES + 1) as f64);
                error = error.max(source.evaluate_point(t)?.distance(fit.evaluate_point(t)?));
            }
        }
        // the pieces share their joint's point: the first piece whole, then each next one
        // without it; a joint knot of multiplicity three
        if i == 0 {
            points.extend_from_slice(pw);
            knots.extend_from_slice(u.get(..u.len() - 1).unwrap_or_default());
        } else {
            points.extend_from_slice(pw.get(1..).unwrap_or_default());
            knots.extend_from_slice(u.get(DEGREE + 1..u.len() - 1).unwrap_or_default());
        }
    }
    let Some(&last) = breaks.last() else {
        return Ok(None);
    };
    knots.push(last);
    let joined = Nurb::new(points, DEGREE, knots)?;
    Ok(Some((BSplineCurve::from_gw_nurb(3, &joined), error)))
}

/// The joint of `first` and `second` nearest the ends of the untransformed
/// `corner` curve (WR-402). Two links closing a loop meet at both ends, and
/// `find_pivot_point` gives both corners the same joint; with one joint this is
/// `find_pivot_point`. Coincidence uses its squared-distance test.
fn pivot_nearest_corner(
    first: &BSplineCurve,
    second: &BSplineCurve,
    tol: f64,
    corner: &BSplineCurve,
) -> Result<Vec3> {
    let point = |c: &BSplineCurve, t: f64| c.evaluate_point(t);
    let (a, b, c) = (
        first.natural_interval(),
        second.natural_interval(),
        corner.natural_interval(),
    );
    let (start1, end1) = (point(first, a.min())?, point(first, a.max())?);
    let (start2, end2) = (point(second, b.min())?, point(second, b.max())?);
    let joints: Vec<Vec3> = [
        (start1, start2),
        (end1, start2),
        (start1, end2),
        (end1, end2),
    ]
    .into_iter()
    .filter(|(p, q)| (*p - *q).length_squared() < tol)
    .map(|(_, q)| q)
    .collect();
    if joints.len() < 2 {
        return find_pivot_point(first, second, tol);
    }
    let (corner_start, corner_end) = (point(corner, c.min())?, point(corner, c.max())?);
    let mut best: Option<(f64, Vec3)> = None;
    for joint in joints {
        let score = joint.distance_squared(corner_start) + joint.distance_squared(corner_end);
        if best.is_none_or(|(least, _)| score < least) {
            best = Some((score, joint));
        }
    }
    match best {
        Some((_, joint)) => Ok(joint),
        None => find_pivot_point(first, second, tol),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::extent1d::Extent1d;

    /// #25333: the ellipse of semi-axes 30 and 20 (a rational quadratic, closed, its
    /// parameter only `C1` at its quarters) and its inward offset by 25 tan 3 degrees as the
    /// taper fits it (a cubic Hermite fit at a thousandth of the B-rep tolerance 1e-5). Reducing
    /// that fit's degree within the tolerance kinks it, so the reduction is refused and the fit
    /// kept; the two are then refitted as polynomial cubics on one knot vector, each within a
    /// tenth of the tolerance of its source, and the offset's rail still closes tangent
    /// continuous where the ellipse does.
    #[test]
    fn a_drafted_ellipse_is_ruled_from_smooth_shared_rails() -> Result<()> {
        use crate::curve::curve::ApproximateCurveOptions;
        use crate::curve::offset_curve::OffsetCurve;
        let r = core::f64::consts::FRAC_1_SQRT_2;
        let (a, b) = (30.0, 20.0);
        let corners = [
            (a, 0.0, 1.0),
            (a, b, r),
            (0.0, b, 1.0),
            (-a, b, r),
            (-a, 0.0, 1.0),
            (-a, -b, r),
            (0.0, -b, 1.0),
            (a, -b, r),
            (a, 0.0, 1.0),
        ];
        let points = corners
            .iter()
            .map(|&(x, y, w)| CPoint::new(x * w, y * w, 0.0, w))
            .collect();
        let knots = vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ];
        let ellipse = BSplineCurve::from_gw_nurb(3, &Nurb::new(points, 2, knots)?);
        assert!(ellipse.is_rational()?);
        let k = Kernel::default();
        let tol = 1e-5;
        let interval = ellipse.natural_interval();
        let exact = Curve::from(OffsetCurve::new(
            3,
            Curve::from(ellipse.clone()),
            interval,
            Vec3::Z,
            25.0 * crate::math::det::tan(3.0_f64.to_radians()),
            false,
        )?);
        let fit = exact.approximate_curve(
            &k,
            &[interval.min(), interval.max()],
            0.001 * tol,
            &ApproximateCurveOptions::default(),
        )?;
        let crate::curve::curve::CurveKind::BSpline(hermite) = fit.curve.into_kind() else {
            return Err(SolidError::sm_err("the offset's fit is not a B-spline"));
        };

        // the reduction kinks the fit: refused, the fit kept as it was
        let mut offset = hermite.clone();
        assert!(reduce_keeping_tangents(&mut offset, tol)?);
        assert_eq!(offset.degree()?, 3);
        assert_eq!(
            offset.number_control_points()?,
            hermite.number_control_points()?
        );

        let (rail, generator) = shared_rails(&offset, &ellipse, RAIL_TOLERANCE * tol)?
            .ok_or_else(|| SolidError::sm_err("no shared rails"))?;
        for c in [&rail, &generator] {
            assert_eq!(c.degree()?, 3);
            assert!(!c.is_rational()?);
        }
        assert_eq!(rail.knots(None)?, generator.knots(None)?);
        // fewer control points than the fit
        assert!(rail.number_control_points()? < hermite.number_control_points()?);
        for i in 0..=1000 {
            let t = f64::from(i) / 1000.0;
            assert!(rail.evaluate_point(t)?.distance(offset.evaluate_point(t)?) <= 0.1 * tol);
            assert!(
                generator
                    .evaluate_point(t)?
                    .distance(ellipse.evaluate_point(t)?)
                    <= 0.1 * tol
            );
        }
        // closed and tangent continuous across the seam, as the ellipse
        assert!(
            rail.evaluate_point(0.0)?
                .distance(rail.evaluate_point(1.0)?)
                < 1e-12
        );
        let (start, end) = (
            derivative(&rail, 0.0, false)?,
            derivative(&rail, 1.0, true)?,
        );
        assert!(turn(start, end) < REDUCED_TURN);
        // and at the quarters, where the pieces join
        for q in [0.25, 0.5, 0.75] {
            let turned = turn(derivative(&rail, q, true)?, derivative(&rail, q, false)?);
            assert!(turned < REDUCED_TURN, "{q}: {turned}");
        }
        Ok(())
    }

    #[test]
    fn missing_face_keeps_the_transform_and_marriage_side_effect() -> Result<()> {
        let mut offset = BSplineCurve::create_line_segment(3, Vec3::Y, Vec3::X + Vec3::Y)?;
        let mut generators = [
            BSplineCurve::create_line_segment(3, Vec3::ZERO, Vec3::X)?,
            BSplineCurve::create_line_segment(3, Vec3::X, Vec3::X + Vec3::Y)?,
        ];
        let map = OffsetMapAttribute::new(0, false, false, 0, 0, 1, None, 0.0);
        let mut unmarried = [false, true];
        let mut missing = false;
        let mut movement = Axis2Placement::IDENTITY;
        movement.translate(2.0 * Vec3::Z);
        let k = Kernel::default();
        let result = ruled_surface_from_offset(
            &k,
            &mut offset,
            Some(map),
            &mut generators,
            [Extent1d::from_min_max(0.0, 1.0); 2],
            false,
            &mut unmarried,
            &mut missing,
            OffsetRuleOptions {
                tolerance: 1e-5,
                same_point_tolerance: 1e-8,
                offset: 1.0,
                movement,
                surface_intersection: false,
            },
        );
        let error = result.err().ok_or_else(|| SolidError::sm_err("test"))?;
        assert_eq!(
            error.primitive_failure(),
            Some(&PrimitiveFailure::OffsetFacesMissing)
        );
        assert_eq!(error.upstream_status(), Some(crate::error::SM_ERR));
        assert!(missing);
        assert_eq!(unmarried, [false, true]);
        assert_eq!(offset.evaluate_point(0.0)?, Vec3::Y + 2.0 * Vec3::Z);
        Ok(())
    }

    /// A missing offset map and an index outside the generators are the caller's input:
    /// refused by name, of class `InvalidInput`, with the `SM_ERR` they replaced; two rule
    /// curves both shorter than twice the tolerance are degenerate.
    #[test]
    fn a_missing_or_wrong_offset_map_is_refused_by_name() -> Result<()> {
        use crate::error::ErrorKind;
        let k = Kernel::default();
        let failure = |map: Option<OffsetMapAttribute>,
                       tolerance: f64|
         -> Result<(PrimitiveFailure, ErrorKind)> {
            let mut offset = BSplineCurve::create_line_segment(3, Vec3::Y, Vec3::X + Vec3::Y)?;
            let mut generators = [
                BSplineCurve::create_line_segment(3, Vec3::ZERO, Vec3::X)?,
                BSplineCurve::create_line_segment(3, Vec3::X, Vec3::X + Vec3::Y)?,
            ];
            let error = ruled_surface_from_offset(
                &k,
                &mut offset,
                map,
                &mut generators,
                [Extent1d::from_min_max(0.0, 1.0); 2],
                false,
                &mut [true, true],
                &mut false,
                OffsetRuleOptions {
                    tolerance,
                    same_point_tolerance: 1e-8,
                    offset: 1.0,
                    movement: Axis2Placement::IDENTITY,
                    surface_intersection: false,
                },
            )
            .err()
            .ok_or_else(|| SolidError::sm_err("test"))?;
            assert_eq!(error.upstream_status(), Some(crate::error::SM_ERR));
            let cause = error
                .primitive_failure()
                .copied()
                .ok_or_else(|| SolidError::sm_err("test"))?;
            Ok((cause, error.kind()))
        };
        let refused = |cause: PrimitiveFailure| (cause, ErrorKind::InvalidInput);
        assert_eq!(
            failure(None, 1e-5)?,
            refused(PrimitiveFailure::OffsetMapMissing)
        );
        let map = OffsetMapAttribute::new(0, false, false, 0, 5, 1, None, 0.0);
        assert_eq!(
            failure(Some(map), 1e-5)?,
            refused(PrimitiveFailure::OffsetMapIndexOutOfRange { index: 5, len: 2 })
        );
        // a corner's other curve
        let corner = OffsetMapAttribute::new(0, true, false, 0, 0, 5, None, 0.0);
        assert_eq!(
            failure(Some(corner), 1e-5)?,
            refused(PrimitiveFailure::OffsetMapIndexOutOfRange { index: 5, len: 2 })
        );
        // the unit offset and generator, both shorter than twice a tolerance of 1
        let map = OffsetMapAttribute::new(0, false, false, 0, 0, 1, None, 0.0);
        match failure(Some(map), 1.0)? {
            (
                PrimitiveFailure::RuledSidesTooShort {
                    lengths: [offset, generator],
                    minimum,
                },
                ErrorKind::Degenerate,
            ) => {
                assert_eq!(minimum, 2.0);
                assert!((offset - 1.0).abs() < 1e-9 && (generator - 1.0).abs() < 1e-9);
            }
            other => panic!("{other:?}"),
        }
        Ok(())
    }

    /// #26829: a quarter of an ellipse (one rational quadratic span) raised to cubic and
    /// refined onto other knots is recognized as that quarter refined, so the wall keeps the
    /// quarter as its edge; the same net with one control point moved by ten times the bound,
    /// or the quarter on another parameter interval, is not.
    #[test]
    fn a_rail_is_its_generator_only_when_refined() -> Result<()> {
        let r = core::f64::consts::FRAC_1_SQRT_2;
        let quarter = |scale: f64| -> Result<BSplineCurve> {
            let points = [(4.875, 0.0, 1.0), (4.875, 18.0, r), (0.0, 18.0, 1.0)]
                .iter()
                .map(|&(x, y, w)| CPoint::new((85.5 + x) * w, y * w, 0.0, w))
                .collect();
            let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0].map(|t| t * scale).to_vec();
            Ok(BSplineCurve::from_gw_nurb(3, &Nurb::new(points, 2, knots)?))
        };
        let generator = quarter(1.0)?;
        let mut rail = generator.clone();
        rail.degree_elevate(3)?;
        rail.insert_knots(&[0.125, 0.25, 0.25, 0.5, 0.7])?;
        let tolerance = RAIL_TOLERANCE * 1e-6;
        assert!(is_refinement(&generator, &rail, tolerance)?);

        let mut points = rail.control_points()?.to_vec();
        let moved = points
            .get_mut(3)
            .ok_or_else(|| SolidError::sm_err("no point"))?;
        moved.y += 10.0 * tolerance * moved.w;
        let (knots, multiplicities) = rail.knots(None)?;
        let full = knots
            .iter()
            .zip(&multiplicities)
            .flat_map(|(&t, &m)| core::iter::repeat_n(t, m))
            .collect();
        let off = BSplineCurve::from_gw_nurb(3, &Nurb::new(points, 3, full)?);
        assert!(!is_refinement(&generator, &off, tolerance)?);

        let mut stretched = quarter(2.0)?;
        stretched.degree_elevate(3)?;
        assert!(!is_refinement(&generator, &stretched, tolerance)?);
        Ok(())
    }
}
