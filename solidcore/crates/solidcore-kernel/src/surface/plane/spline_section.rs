//! Plane sections of a loft between translated spline profiles. If each row has a constant signed
//! height and the heights have opposite signs, the plane equation on the net
//! is linear in the loft parameter and independent of the profile parameter.
//! The isocurve keeps the knots of the profile, including across joined spans. Where two
//! breaks of the profile are so close that the piece between them is shorter than a curve can be,
//! that piece is left out ([`without_short_pieces`]) and the section is the profile's own curve
//! before it and its own curve after it.
//! A wall that isn't level has its net rounded, so its rows are a rounding off a constant
//! height ([`ROUNDING`]): the isocurve stands for the section as long as no point of the
//! section lies farther from it than a small share of the tolerance ([`ISO_SHARE`]), and as
//! an edge can carry it: a profile with a kink, with a bend the check of an edge's curve
//! refuses or of very many spans ([`MOST_SPANS`]) goes the general way.
//!
//! [`rulings`] is the other way round: the two rows are one profile moved along a
//! straight line that runs along the plane, so the section is that line at each
//! place the profile meets the plane. [`add_lost_crossings`] adds those the general
//! intersector lost.

use std::f64::consts::PI;

use super::p2::{ClipPurpose, PlaneOwner};
use super::Plane;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{Result, SolidError};
use crate::geom::assert_array::ObjectKey;
use crate::geom::expansion as exact;
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::ZONE_TOL_3D;
use crate::geom::vector3d::Point3;
use crate::kernel::{Dip, Kernel};
use crate::math::{det, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_curve::p3::COSINE_TOL;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::{BSplineSurface, IsoCurveOptions, SurfParamType};
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::nurbs::srf_basic::Direction;
use crate::surface::surf_of_extrusion::{CurveOrientType, SurfOfExtrusion};
use crate::surface::surface::p2::{SurfaceIntersection, TsectCurveType};
use crate::surface::surface::Surface;

fn height(plane: &Plane, p: CPoint) -> Option<Vec<f64>> {
    if (p.w != NOW && p.w != 1.0) || p.z == NOZ {
        return None;
    }
    let o = plane.position().origin();
    let n = plane.position().z_axis();
    let component = |x, origin, normal| exact::scale(&exact::sub(&[x], &[origin]), normal);
    let xy = exact::add(&component(p.x, o.x, n.x)?, &component(p.y, o.y, n.y)?);
    Some(exact::add(&xy, &component(p.z, o.z, n.z)?))
}

/// How far off its row's height, or off the translate, a control point may be, over the largest
/// coordinate of the net and the plane: what a turn of the net and of the plane leaves of each
/// (a few roundings apiece). More than that is a wall of another shape.
const ROUNDING: f64 = 64.0 * f64::EPSILON;

/// The share of the section's tolerance the isocurve may lie off the section by: the rounding
/// of a turned net is far below it unless its rulings run almost along the plane.
const ISO_SHARE: f64 = 0.01;

/// The most spans a profile may have for its rounded wall's isocurve to stand for the section.
/// The walk that tells whether a point is inside a loop
/// ([`crate::query::r#loop::contains_uv_point`]) takes 20 steps along an edge at the least,
/// however many waves the edge has: with fewer steps than spans it can pass over a whole wave
/// and take a point beside it for one outside.
const MOST_SPANS: usize = 20;

/// An isocurve that is a section ([`iso_parameter`]).
struct Iso {
    direction: SurfParamType,
    t: f64,
    /// Whether the spline has several spans along its rulings.
    multi_span: bool,
    /// Whether the net is one profile and its translates to the last digit, each at one height.
    exact: bool,
    /// How many spans the profile has.
    profile_spans: usize,
}

/// The largest size of `x`'s sum, `0.0` where it is exactly nothing.
fn size(x: &[f64]) -> f64 {
    if exact::is_zero(x) {
        0.0
    } else {
        exact::to_f64(x).abs()
    }
}

/// The isocurve of `spline` that is its section by `plane`. `None` where the net is not one profile and
/// its translates, each at one height over the plane, the first and the last either side of it,
/// or where a point of the section may lie farther than `allowed` from the isocurve.
///
/// Every control height of row `r` is within `e` of the first one `h_r`, so every point of the
/// row is (the weights are one). A ruling between rows `r` and `r + 1` then meets the plane
/// within `e / (|h_r+1 - h_r| - 2 e)` of its length from the isocurve.
fn iso_parameter(spline: &BSplineSurface, plane: &Plane, allowed: f64) -> Option<Iso> {
    let net = spline.gw_nurb()?;
    let (direction, knots, rows, last) = match (net.p(), net.n(), net.q(), net.m()) {
        (1, rows, degree, last) if rows >= 1 && degree > 1 => {
            (SurfParamType::U, net.u_knots(), rows, last)
        }
        (degree, last, 1, rows) if rows >= 1 && degree > 1 => {
            (SurfParamType::V, net.v_knots(), rows, last)
        }
        _ => return None,
    };
    let multi_span = rows > 1;
    // Multi-span degree-1 translated extrusions arise when extending a spline wall.
    // Restrict the multi-span fast path to closed profiles (e.g. periodic spline loops)
    // so open extended extrusions stay on the general surface intersector.
    if multi_span {
        let profile_dir = if direction == SurfParamType::U {
            Direction::V
        } else {
            Direction::U
        };
        if !net.is_closed(profile_dir) {
            return None;
        }
    }
    // A clamped degree-1 knot vector with `rows + 1` control rows has length `rows + 3`:
    // `[k_0, k_0, k_1, ..., k_{rows-1}, k_rows, k_rows]`, with strictly increasing spans.
    if knots.len() != rows.checked_add(3)? {
        return None;
    }
    #[allow(clippy::float_cmp)] // clamped end knots repeated as stored
    let clamped = knots.first() == knots.get(1) && knots.get(rows + 1) == knots.get(rows + 2);
    if !clamped {
        return None;
    }
    let span_knots = knots.get(1..=rows + 1)?;
    if !span_knots.windows(2).all(|w| matches!(w, [a, b] if a < b)) {
        return None;
    }
    let at = |row: usize, i: usize| -> Option<CPoint> {
        if direction == SurfParamType::U {
            net.cpt(row, i).ok()
        } else {
            net.cpt(i, row).ok()
        }
    };
    // The profile and its translates have the same knots and derivatives. On a
    // twisted ruled surface the rails used to construct adjoining rounds also
    // depend on the surface parameterization; keep their usual intersection.
    let displacement = |p: CPoint, q: CPoint| {
        [(p.x, q.x), (p.y, q.y), (p.z, q.z)].map(|(x, y)| exact::sub(&[y], &[x]))
    };
    let mut heights: Vec<Vec<f64>> = Vec::new();
    for row in 0..=rows {
        heights.push(height(plane, at(row, 0)?)?);
    }
    let first_h = heights.first()?;
    let last_h = heights.last()?;
    if exact::sign(first_h) * exact::sign(last_h) != -1 {
        return None;
    }
    let overall = exact::sign(&exact::sub(last_h, first_h));
    if overall == 0 {
        return None;
    }
    for w in heights.windows(2) {
        let [a, b] = w else {
            return None;
        };
        if exact::sign(&exact::sub(b, a)) != overall {
            return None;
        }
    }
    // How far the control points of a row lie off its height, and the net off the translates.
    let origin = plane.position().origin();
    let mut reach = origin.x.abs().max(origin.y.abs()).max(origin.z.abs());
    let mut uneven = 0.0_f64;
    for (row, h_row) in heights.iter().enumerate() {
        for i in 0..=last {
            let p = at(row, i)?;
            reach = reach.max(p.x.abs()).max(p.y.abs()).max(p.z.abs());
            uneven = uneven.max(size(&exact::sub(&height(plane, p)?, h_row)));
        }
    }
    let rounding = ROUNDING * reach;
    let mut exact = uneven <= 0.0;
    for row in 0..rows {
        let shift = displacement(at(row, 0)?, at(row + 1, 0)?);
        let mut skew = 0.0_f64;
        for i in 1..=last {
            for (delta, reference) in displacement(at(row, i)?, at(row + 1, i)?)
                .iter()
                .zip(&shift)
            {
                skew = skew.max(size(&exact::sub(delta, reference)));
            }
        }
        exact &= skew <= 0.0;
        let ruling: f64 = shift.iter().map(|x| size(x)).sum::<f64>() + 3.0 * skew;
        let rise = size(&exact::sub(heights.get(row + 1)?, heights.get(row)?));
        let clear = rise - 2.0 * uneven;
        let near =
            uneven.max(skew) <= rounding && clear > 0.0 && uneven * ruling <= allowed * clear;
        if !near {
            return None;
        }
    }
    // The first and the last row lie wholly either side of the plane.
    if !(size(first_h) > uneven && size(last_h) > uneven) {
        return None;
    }
    let profile_knots = if direction == SurfParamType::U {
        net.v_knots()
    } else {
        net.u_knots()
    };
    let found = |t: f64| Iso {
        direction,
        t,
        multi_span,
        exact,
        profile_spans: profile_knots
            .windows(2)
            .filter(|w| matches!(w, [a, b] if a < b))
            .count(),
    };
    let lo = *span_knots.first()?;
    let hi = *span_knots.last()?;
    for row in 0..rows {
        let a = heights.get(row)?;
        let b = heights.get(row + 1)?;
        let sa = exact::sign(a);
        let sb = exact::sign(b);
        let k0 = *span_knots.get(row)?;
        let k1 = *span_knots.get(row + 1)?;
        if sa == 0 {
            return (k0 > lo && k0 < hi).then(|| found(k0));
        }
        if sa * sb == -1 {
            let fraction = exact::to_f64(a) / exact::to_f64(&exact::sub(a, b));
            let t = (k1 - k0).mul_add(fraction, k0);
            return (t > k0 && t < k1).then(|| found(t));
        }
    }
    None
}

fn section_uv_curves(
    plane: &Plane,
    direction: SurfParamType,
    t: f64,
    curve: &Curve,
) -> Result<Option<(Curve, Curve)>> {
    let ivl = curve.natural_interval();
    let (s0, s1) = (ivl.min(), ivl.max());
    if !(s0 < s1 && s0.is_finite() && s1.is_finite()) {
        return Ok(None);
    }
    let (p0, p1) = if direction == SurfParamType::U {
        (CPoint::new(t, s0, NOZ, NOW), CPoint::new(t, s1, NOZ, NOW))
    } else {
        (CPoint::new(s0, t, NOZ, NOW), CPoint::new(s1, t, NOZ, NOW))
    };
    let spline_uv = Curve::from(BSplineCurve::from_nurb(
        NurbCurve::new(vec![p0, p1], 1, vec![s0, s0, s1, s1])?,
        2,
        false,
    ));
    let CurveKind::BSpline(bsp) = curve.kind() else {
        return Ok(None);
    };
    let Some(nurb) = bsp.gw_nurb() else {
        return Ok(None);
    };
    let mut uv_pw = Vec::new();
    for &pt in nurb.cpts() {
        if (pt.w != NOW && pt.w != 1.0) || pt.z == NOZ {
            return Ok(None);
        }
        let uv = plane.project_point_to_uv_domain(Point3::new(pt.x, pt.y, pt.z));
        if !(uv.x.is_finite() && uv.y.is_finite()) {
            return Ok(None);
        }
        uv_pw.push(CPoint::new(uv.x, uv.y, NOZ, NOW));
    }
    let plane_uv = Curve::from(BSplineCurve::from_nurb(
        NurbCurve::new(uv_pw, nurb.degree(), nurb.knots().to_vec())?,
        2,
        false,
    ));
    Ok(Some((spline_uv, plane_uv)))
}

/// How close all the control points of a piece lie where the check of a B-spline curve refuses it
/// (`BSplineCurve::has_internal_pole` as the check calls it).
const PIECE_TOL: f64 = ZONE_TOL_3D / 10.0;

/// What is left of an isocurve without its pieces that are too short to be curves.
struct Parts {
    /// The isocurve itself, or its parts before, between, and after the pieces left out.
    curves: Vec<Curve>,
    /// Whether it still has a piece that only a trace can do without.
    traced: bool,
}

/// `curve` without its pieces too short to be curves. Each lies between two full breaks (knots as
/// often as the degree), a hair apart, where the curve runs straight on. The parts on either side
/// keep every knot and control point, so they are the isocurve itself, at its own parameters: a
/// trim on the wall or the plane that follows it still does. Between two parts there is a gap as
/// long as the piece, which must be within `tolerance`.
///
/// A piece where the two breaks turn a corner together stays. One that does not lie between two
/// full breaks, or is longer than `tolerance`, is for a trace.
fn without_short_pieces(curve: BSplineCurve, tolerance: f64) -> Result<Parts> {
    let mut curves = Vec::new();
    let mut traced = false;
    if let Some(nurb) = curve.gw_nurb() {
        let (points, knots, degree) = (nurb.cpts(), nurb.knots(), nurb.degree());
        // the first control point of the part being read, and of the next span to look at
        let (mut start, mut next) = (0, 0);
        while let Some(first) = short_piece(points, knots, degree, next) {
            let last = first + degree;
            next = first + 1;
            match piece_between_breaks(points, knots, degree, first) {
                Some(Piece::Straight(gap)) if gap <= tolerance => {
                    curves.extend(part(points, knots, degree, start, first)?);
                    (start, next) = (last, last);
                }
                Some(Piece::Corner) => {}
                Some(Piece::Straight(_)) | None => traced = true,
            }
        }
        if start > 0 {
            let end = points.len().saturating_sub(1);
            curves.extend(part(points, knots, degree, start, end)?);
        }
    }
    if curves.is_empty() {
        curves.push(Curve::from(curve));
    }
    Ok(Parts { curves, traced })
}

/// A short piece between two full breaks.
enum Piece {
    /// The curve runs straight on across it; the distance between its ends.
    Straight(f64),
    /// The curve turns there.
    Corner,
}

/// The short piece with the control points `first..=first + degree`, where it lies between two
/// full breaks with a span on either side.
fn piece_between_breaks(
    points: &[CPoint],
    knots: &[f64],
    degree: usize,
    first: usize,
) -> Option<Piece> {
    let last = first + degree;
    let at = |i: usize| points.get(i).map(|p| p.to_euclid());
    let (start, end) = (*knots.get(last)?, *knots.get(last + 1)?);
    let full = |copies: &[f64], t: f64| copies.iter().all(|&copy| copy == t);
    let breaks = *knots.get(first)? < start
        && full(knots.get(first + 1..=last)?, start)
        && full(knots.get(last + 1..=last + degree)?, end)
        && *knots.get(last + 1 + degree)? > end;
    if !breaks {
        return None;
    }
    let (before, from) = (at(first.checked_sub(1)?)?, at(first)?);
    let (to, after) = (at(last)?, at(last + 1)?);
    let straight = match ((from - before).unitize(), (after - to).unitize()) {
        (Ok(arriving), Ok(leaving)) => arriving.dot(leaving) > COSINE_TOL,
        _ => false,
    };
    Some(if straight {
        Piece::Straight(from.distance(to))
    } else {
        Piece::Corner
    })
}

/// The part of a curve with the control points `start..=end`, each of the two an end of the curve
/// or at a full break of it. `None` for less than a span.
fn part(
    points: &[CPoint],
    knots: &[f64],
    degree: usize,
    start: usize,
    end: usize,
) -> Result<Option<Curve>> {
    let (Some(own), Some(spans)) = (points.get(start..=end), knots.get(start..=end + degree + 1))
    else {
        return Ok(None);
    };
    if end < start + degree {
        return Ok(None);
    }
    let mut spans = spans.to_vec();
    // a break holds the knot as often as the degree, an end once more
    if start > 0 {
        if let (Some(outer), Some(&t)) = (spans.first_mut(), knots.get(start + degree)) {
            *outer = t;
        }
    }
    if end + 1 < points.len() {
        if let (Some(outer), Some(&t)) = (spans.last_mut(), knots.get(end + 1)) {
            *outer = t;
        }
    }
    let nurb = NurbCurve::new(own.to_vec(), degree, spans)?;
    Ok(Some(Curve::from(BSplineCurve::from_nurb(nurb, 3, false))))
}

/// The first control point, from `from` on, of a knot span whose control points all lie within
/// [`PIECE_TOL`] of it.
fn short_piece(points: &[CPoint], knots: &[f64], degree: usize, from: usize) -> Option<usize> {
    (from..points.len()).find(|&first| {
        let last = first + degree;
        let spans = matches!((knots.get(last), knots.get(last + 1)), (Some(a), Some(b)) if a < b);
        spans
            && points.get(first..=last).is_some_and(|piece| {
                let mut piece = piece.iter().map(|p| p.to_euclid());
                piece
                    .next()
                    .is_some_and(|from| piece.all(|p| from.closer_than(PIECE_TOL, p)))
            })
    })
}

/// Whether `curve` passes the check of an edge's curve: no kink, no point it stands still at and
/// no bend too sharp for its length. The general way cuts a section at those.
fn makes_an_edge(k: &Kernel, curve: &Curve) -> Result<bool> {
    let CurveKind::BSpline(spline) = curve.kind() else {
        return Ok(false);
    };
    spline.assert_valid(k, None, true, ObjectKey(0))
}

pub(crate) fn intersect(
    k: &Kernel,
    spline: &BSplineSurface,
    domain: &Extent2d,
    plane: &Plane,
    plane_domain: &Extent2d,
    tolerance: f64,
) -> Result<Option<SurfaceIntersection>> {
    let allowed = ISO_SHARE * tolerance.min(k.tolerances.zone_tol_3d);
    let Some(Iso {
        direction,
        t,
        multi_span,
        exact,
        profile_spans,
    }) = iso_parameter(spline, plane, allowed)
    else {
        return Ok(None);
    };
    if !exact && (profile_spans > MOST_SPANS || k.contact_readings().traces_turned_walls()) {
        return Ok(None);
    }
    let interval = if direction == SurfParamType::U {
        domain.u_interval()
    } else {
        domain.v_interval()
    };
    let natural = spline.natural_uv_domain();
    let interior = interval.min() < t && t < interval.max();
    if !(interior
        && natural.contains_point(domain.min(), 0.0)
        && natural.contains_point(domain.max(), 0.0))
    {
        return Ok(None);
    }
    let iso = spline.create_iso_parametric_curve(
        k,
        direction,
        t,
        IsoCurveOptions {
            domain: Some(*domain),
            uv_iso_curve: false,
        },
    )?;
    let Parts { curves, traced } = without_short_pieces(iso.curve, tolerance)?;
    // A part ends at a break, a hair from the next one: a trim found by dropping it onto the wall
    // can start on the piece left out. Both its trims are known.
    let known_trims = multi_span || curves.len() > 1;
    let mut clipped = Vec::new();
    for curve in curves {
        let clip = plane.clip_curve(k, plane_domain, &curve, tolerance, ClipPurpose::Section)?;
        if !clip.proper_crossings {
            return Ok(None);
        }
        clipped.extend(clip.curves);
    }
    if clipped.is_empty() {
        return Ok(None);
    }
    let mut result = SurfaceIntersection::default();
    for curve in clipped {
        // A short piece that could not be left out: the general intersector's trace merges it
        // (`SurfaceIntersector::collapse_pole_spans`, at the same tolerance).
        if traced {
            if let CurveKind::BSpline(piece) = curve.kind() {
                if piece.has_internal_pole(k, PIECE_TOL)? {
                    return Ok(None);
                }
            }
        }
        if !exact && !makes_an_edge(k, &curve)? {
            return Ok(None);
        }
        let Some(bound) = plane
            .curve_deviation(&curve)
            .filter(|&gap| gap <= tolerance)
        else {
            return Ok(None);
        };
        let kind = if curve.is_degenerate(k, EFF_ZERO, None)? {
            TsectCurveType::Touching
        } else {
            TsectCurveType::Crossing
        };
        let (uv1, uv2) = if known_trims {
            if kind == TsectCurveType::Touching {
                return Ok(None);
            }
            let Some((spline_uv, plane_uv)) = section_uv_curves(plane, direction, t, &curve)?
            else {
                return Ok(None);
            };
            (Some(spline_uv), Some(plane_uv))
        } else {
            (None, None)
        };
        result.curves_3d.push(curve);
        result.curve_types.push(kind);
        result.deviations.push(bound);
        result.surface1_uv_curves.push(uv1);
        result.surface2_uv_curves.push(uv2);
    }
    if !exact {
        k.contact_readings().note_walls_own_curve();
    }
    Ok(Some(result))
}

/// A spline net that is one profile and its exact translate, joined by straight lines.
struct Swept<'a> {
    /// Whether the straight direction is u.
    along_u: bool,
    degree: usize,
    profile_knots: &'a [f64],
    /// The two parameters the rows stand at.
    rows_at: (f64, f64),
    /// The first row's control points.
    profile: Vec<CPoint>,
    /// From a point of the first row to its image on the second.
    by: Point3,
}

fn swept(spline: &BSplineSurface) -> Option<Swept<'_>> {
    let net = spline.gw_nurb()?;
    let (along_u, degree, last, profile_knots, ruling_knots) =
        match (net.p(), net.n(), net.q(), net.m()) {
            (1, 1, degree, last) if degree > 1 => {
                (true, degree, last, net.v_knots(), net.u_knots())
            }
            (degree, last, 1, 1) if degree > 1 => {
                (false, degree, last, net.u_knots(), net.v_knots())
            }
            _ => return None,
        };
    let &[a, b, c, d] = ruling_knots else {
        return None;
    };
    #[allow(clippy::float_cmp)] // clamped end knots repeated as stored
    let clamped = a == b && c == d && b < c;
    if !clamped {
        return None;
    }
    let row = |row: usize| -> Option<Vec<CPoint>> {
        (0..=last)
            .map(|i| {
                let p = if along_u {
                    net.cpt(row, i)
                } else {
                    net.cpt(i, row)
                };
                p.ok().filter(|p| (p.w == NOW || p.w == 1.0) && p.z != NOZ)
            })
            .collect()
    };
    let (low, high) = (row(0)?, row(1)?);
    let shift = |p: &CPoint, q: &CPoint| {
        [(p.x, q.x), (p.y, q.y), (p.z, q.z)].map(|(x, y)| exact::sub(&[y], &[x]))
    };
    let (first, moved) = (low.first()?, high.first()?);
    let by = shift(first, moved);
    let translated = low.iter().zip(&high).all(|(p, q)| {
        shift(p, q)
            .iter()
            .zip(&by)
            .all(|(delta, reference)| exact::is_zero(&exact::sub(delta, reference)))
    });
    let by = Point3::new(moved.x - first.x, moved.y - first.y, moved.z - first.z);
    translated.then_some(Swept {
        along_u,
        degree,
        profile_knots,
        rows_at: (b, c),
        profile: low,
        by,
    })
}

/// A profile's height over a plane along its parameter: the spline of the control points'
/// heights, held in the x coordinate.
struct HeightProfile {
    height: Curve,
    degree: usize,
    knots: Vec<f64>,
    /// Two heights closer than this are not told apart.
    noise: f64,
}

impl HeightProfile {
    /// `None` when the heights are not finite or their evaluation has no error bound.
    fn new(net: &Swept<'_>, plane: &Plane) -> Result<Option<Self>> {
        let Some(heights) = net
            .profile
            .iter()
            .map(|&p| {
                let h = exact::to_f64(&height(plane, p)?);
                h.is_finite().then_some(CPoint::new(h, 0.0, 0.0, NOW))
            })
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(None);
        };
        let knots = net.profile_knots.to_vec();
        let height = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(heights, net.degree, knots.clone())?,
            3,
            false,
        ));
        // One evaluation's bound is over a hundred times the rounding of the control heights. A
        // comparison has two evaluations.
        let start = height.natural_interval().min();
        Ok(height.point_error_bound(start).map(|error| Self {
            height,
            degree: net.degree,
            knots,
            noise: 4.0 * error,
        }))
    }

    /// The distance from the plane at `t`.
    fn gap(&self, k: &Kernel, t: f64) -> Result<f64> {
        Ok(self.height.evaluate_point(k, t)?.x.abs())
    }

    /// The heights between `start` and `end`. On each knot span the height is a polynomial of
    /// degree `n`, read at the `2 n` Chebyshev points. The largest of those readings is at least
    /// `cos(pi / 4)` of the polynomial's largest value there (Ehlich and Zeller).
    fn readings(&self, k: &Kernel, start: f64, end: f64) -> Result<Vec<f64>> {
        let mut readings = Vec::new();
        let count = 2 * self.degree;
        for span in self.knots.windows(2) {
            let &[a, b] = span else {
                continue;
            };
            let (a, b) = (a.max(start), b.min(end));
            if a >= b {
                continue;
            }
            for i in 0..count {
                let angle = PI * (2 * i + 1) as f64 / (2 * count) as f64;
                let t = 0.5 * (a + b) + 0.5 * (b - a) * det::cos(angle);
                readings.push(self.height.evaluate_point(k, t)?.x);
            }
        }
        Ok(readings)
    }

    /// Whether the profile leaves the plane between `from` and `to`: somewhere between them
    /// it is farther from the plane than at either. Between two true contacts, where the
    /// height is zero, no departure above the noise is missed by more than the factor of
    /// [`Self::readings`].
    fn leaves_between(&self, k: &Kernel, from: (f64, f64), to: (f64, f64)) -> Result<bool> {
        let bar = from.1.max(to.1) + self.noise;
        let (start, end) = (from.0.min(to.0), from.0.max(to.0));
        Ok(self.readings(k, start, end)?.iter().any(|h| h.abs() > bar))
    }

    /// The side of the plane the profile runs on between `start` and `end`: `Some(true)` above
    /// it. `None` where it reads on both sides, or nowhere farther from it than the noise.
    fn side_between(&self, k: &Kernel, start: f64, end: f64) -> Result<Option<bool>> {
        let readings = self.readings(k, start, end)?;
        let above = readings.iter().any(|&h| h > self.noise);
        let below = readings.iter().any(|&h| h < -self.noise);
        Ok((above != below).then_some(above))
    }

    /// Whether the profile truly touches the plane at the turning point of its height nearest
    /// `at`, searched by Newton's method between `start` and `end`: its height there is zero
    /// within the noise. A side that stops short of the plane, or dips through it and comes
    /// back, by a few nanometres has a turning point too, but not on the plane.
    fn touches(&self, k: &Kernel, at: f64, start: f64, end: f64) -> Result<bool> {
        let mut t = at;
        for _ in 0..TOUCH_STEPS {
            let read = self.height.evaluate(k, t, 2, false, false)?;
            let (Some(slope), Some(bend)) = (read.get(1), read.get(2)) else {
                return Ok(false);
            };
            if bend.x == 0.0 {
                break;
            }
            let next = t - slope.x / bend.x;
            if !next.is_finite() || next <= start || next >= end {
                return Ok(false);
            }
            if next == t {
                break;
            }
            t = next;
        }
        Ok(self.gap(k, t)? <= self.noise)
    }

    /// The places among `places` where the profile crosses the plane, if `places`, in the
    /// profile's order, are all its contacts with the plane between `start` and `end`, with a true
    /// touch among them (#38047, review); `None` if that is not shown. The profile must stay on
    /// one side of the plane between two neighbours, and where it is on the same side before and
    /// after a place, it must truly touch the plane there ([`Self::touches`]). Then no contact is
    /// missing. A side that misses a touch by a few nanometres has none, or two crossings close
    /// together, and is left to the general intersector.
    fn crossings(
        &self,
        k: &Kernel,
        start: f64,
        end: f64,
        places: &[f64],
    ) -> Result<Option<Vec<f64>>> {
        let mut touched = false;
        let mut crossed = Vec::new();
        let mut from = start;
        let mut before: Option<bool> = None;
        for (i, &t) in places.iter().enumerate() {
            let to = places.get(i + 1).copied().unwrap_or(end);
            // (a place at the very end of the profile has one side only)
            if t > from {
                before = self.side_between(k, from, t)?;
                if before.is_none() {
                    return Ok(None);
                }
            }
            if to > t {
                let Some(after) = self.side_between(k, t, to)? else {
                    return Ok(None);
                };
                if before == Some(after) {
                    if !self.touches(k, t, from, to)? {
                        return Ok(None);
                    }
                    touched = true;
                } else if before.is_some() {
                    crossed.push(t);
                }
            }
            from = t;
        }
        Ok(touched.then_some(crossed))
    }
}

/// The most Newton steps to a turning point ([`HeightProfile::touches`]): at a contact of
/// fourth order each step takes a third off the distance, so these take it below 1e-11 of itself.
const TOUCH_STEPS: usize = 64;

/// Which rulings of a section to keep: one for each place the profile meets the plane.
///
/// Where the profile lies almost flat on the plane, the solver stops at several parameters
/// of one contact (a quartic touch gave five). Neighbouring tangent solutions are two places
/// only when the profile leaves the plane between them. Otherwise the contact goes on from
/// one to the other, and the solution nearer to the plane stands for both. A touch and a
/// crossing further on always have such a departure between them: the height is zero at both
/// and is not zero between.
fn separate_places(
    k: &Kernel,
    profile: &HeightProfile,
    places: &[f64],
    types: &[TsectCurveType],
) -> Result<Vec<usize>> {
    let mut kept: Vec<usize> = Vec::new();
    // the last kept solution, when it is tangent: its parameter and distance
    let mut last: Option<(f64, f64)> = None;
    for (i, (&t, &kind)) in places.iter().zip(types).enumerate() {
        if kind != TsectCurveType::Tangent {
            last = None;
            kept.push(i);
            continue;
        }
        let here = (t, profile.gap(k, t)?);
        if let Some(before) = last {
            if !profile.leaves_between(k, before, here)? {
                if here.1 < before.1 {
                    kept.pop();
                    kept.push(i);
                    last = Some(here);
                }
                continue;
            }
        }
        kept.push(i);
        last = Some(here);
    }
    Ok(kept)
}

/// Adds to `found`, the section the general intersector gave a spline wall and a plane, the
/// crossings of the two that it lost ([`rulings`]).
///
/// A plane within a few degrees of the wall is where the general march is weak: a profile
/// that touches the plane and crosses it a little further on gave the touch alone (#38047).
/// Each line found belongs to the ruling nearest to it, and a crossing with none is lost. What was
/// found is never changed: where every crossing has its line, the section stays as it is. A
/// touch without one is not added, as the wall is on the same side of the plane before and
/// after it.
///
/// A crossing close behind its touch makes a strip far thinner than the tolerance, which a boolean
/// may put on the wrong side, and whose edges a later offset cannot move. So an added crossing is
/// noted with where the wall is farthest from the plane between two contacts
/// ([`AddedCrossings`](crate::kernel::AddedCrossings)): a boolean keeps it only where its result
/// without it is refused, or is wrong at one of those points.
pub(crate) fn add_lost_crossings(
    k: &Kernel,
    spline: &BSplineSurface,
    domain: &Extent2d,
    plane: &Plane,
    plane_domain: &Extent2d,
    approx_tol_3d: Option<f64>,
    found: &mut SurfaceIntersection,
) -> Result<()> {
    let readings = k.contact_readings();
    if !readings.adds_crossings() {
        return Ok(());
    }
    let Some(Rulings {
        section,
        crossing,
        dips,
    }) = rulings(k, spline, domain, plane, plane_domain, approx_tol_3d)?
    else {
        return Ok(());
    };
    // each ruling by a point of it and its unit direction
    let mut lines = Vec::new();
    for curve in &section.curves_3d {
        let ends = curve.natural_interval();
        let from = curve.evaluate_point(k, ends.min())?;
        let Some((_, along)) = (curve.evaluate_point(k, ends.max())? - from).length_and_unit()
        else {
            return Ok(());
        };
        lines.push((from, along));
    }
    let mut lost = crossing;
    for (curve, kind) in found.curves_3d.iter().zip(&found.curve_types) {
        if *kind == TsectCurveType::Touching {
            continue; // a point is no line
        }
        let ends = curve.natural_interval();
        let middle = curve.evaluate_point(k, 0.5 * (ends.min() + ends.max()))?;
        let nearest = lines
            .iter()
            .map(|(from, along)| (middle - *from).cross(*along).length())
            .enumerate()
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some(own) = nearest.and_then(|(i, _)| lost.get_mut(i)) {
            *own = false;
        }
    }
    let count = found.curves_3d.len();
    found.surface1_uv_curves.resize(count, None);
    found.surface2_uv_curves.resize(count, None);
    let rulings = section
        .curves_3d
        .into_iter()
        .zip(section.curve_types)
        .zip(section.deviations);
    for (((curve, kind), deviation), lost) in rulings.zip(lost) {
        if lost {
            readings.crossings().note_wall();
            readings.crossings().note_dips(&dips);
            found.curves_3d.push(curve);
            found.curve_types.push(kind);
            found.deviations.push(deviation);
            found.surface1_uv_curves.push(None);
            found.surface2_uv_curves.push(None);
        }
    }
    Ok(())
}

/// A wall's plane section ([`rulings`]).
struct Rulings {
    section: SurfaceIntersection,
    /// Which of its rulings are crossings.
    crossing: Vec<bool>,
    /// Where the wall is farthest from the plane between each two neighbouring contacts, on the
    /// stretch of the rulings that lies on both.
    dips: Vec<Dip>,
}

/// Points at which a profile's height is read between two contacts ([`dips_between`]).
const DIP_READINGS: u32 = 16;

/// Where the profile `generator` with the `heights` is farthest from the plane between each two
/// neighbours of `ends`, moved by `along` onto the stretch of the rulings that is looked at. How
/// far is given in units of `tolerance`.
fn dips_between(
    k: &Kernel,
    generator: &Curve,
    (heights, plane): (&HeightProfile, &Plane),
    ends: &[f64],
    along: Point3,
    tolerance: f64,
) -> Result<Vec<Dip>> {
    let (origin, normal, _) = plane.is_planar();
    let mut dips = Vec::new();
    for pair in ends.windows(2) {
        let &[a, b] = pair else { continue };
        if a >= b {
            continue;
        }
        let (mut far, mut farthest) = (0.0_f64, a);
        for i in 1..DIP_READINGS {
            let t = a + (b - a) * (f64::from(i) / f64::from(DIP_READINGS));
            let gap = heights.gap(k, t)?;
            if gap > far {
                (far, farthest) = (gap, t);
            }
        }
        let at = generator.evaluate_point(k, farthest)? + along;
        let middle = at - 0.5 * normal.dot(at - origin) * normal;
        dips.push(Dip {
            at: [at.x, at.y, at.z],
            middle: [middle.x, middle.y, middle.z],
            tolerances: far / tolerance,
        });
    }
    Ok(dips)
}

/// The plane section of a spline wall that is one profile moved along a straight line (an
/// extrusion kept as its net, as a body read from a record holds it), solved on the profile
/// as the surface of extrusion's own section is, and which of its rulings are crossings. `None`
/// where that is not certain: the rows are not exact translates, the line does not run along the
/// plane, the profile's section is refused, or no ruling is tangent to it.
///
/// One contact gives one ruling ([`separate_places`]), and the rulings are given only where they
/// are shown to be all of them, with a true touch among them ([`HeightProfile::crossings`]).
fn rulings(
    k: &Kernel,
    spline: &BSplineSurface,
    domain: &Extent2d,
    plane: &Plane,
    plane_domain: &Extent2d,
    approx_tol_3d: Option<f64>,
) -> Result<Option<Rulings>> {
    let Some(net) = swept(spline) else {
        return Ok(None);
    };
    let (Some(&start), Some(&end), Some(first)) = (
        net.profile_knots.first(),
        net.profile_knots.last(),
        net.profile.first(),
    ) else {
        return Ok(None);
    };
    let origin = Point3::new(first.x, first.y, first.z);
    let (profile, ruling) = if net.along_u {
        (domain.v_interval(), domain.u_interval())
    } else {
        (domain.u_interval(), domain.v_interval())
    };
    // the extrusion runs from 0 to 1 over the net's two rows
    let (low, high) = net.rows_at;
    let v0 = (ruling.min() - low) / (high - low);
    let v1 = (ruling.max() - low) / (high - low);
    if !(v0 >= 0.0 && v1 <= 1.0 && profile.min() >= start && profile.max() <= end) {
        return Ok(None);
    }
    let Some(heights) = HeightProfile::new(&net, plane)? else {
        return Ok(None);
    };
    let knots = net.profile_knots.to_vec();
    let generator = Curve::from(BSplineCurve::from_nurb(
        NurbCurve::new(net.profile, net.degree, knots)?,
        3,
        false,
    ));
    let mut extrusion = SurfOfExtrusion::new(
        k,
        generator.clone(),
        origin,
        net.by,
        Extent2d::from_bounds(start, 0.0, end, 1.0),
        false,
    )?;
    // a profile swept within its own plane has no rulings to solve for
    if matches!(
        extrusion.orientation(),
        CurveOrientType::Linear | CurveOrientType::Coplanar
    ) {
        return Ok(None);
    }
    extrusion.make_nurb(k)?;
    let this = Surface::from(extrusion.clone_exact());
    let mut places = Vec::new();
    let solved = extrusion.intersect_with_plane_on(
        k,
        &this,
        &Extent2d::from_bounds(profile.min(), v0, profile.max(), v1),
        plane,
        PlaneOwner::NoFace,
        plane_domain,
        approx_tol_3d,
        &mut places,
    );
    // this only adds to a section the general intersector has: refused, there is nothing to add
    // (a side that lies on the plane to fourth order asks for the plane's face, which it has not)
    let section = match solved {
        Ok(section) => section,
        Err(e) if e.is_cancelled() || matches!(e, SolidError::PreparationRequired { .. }) => {
            return Err(e);
        }
        Err(_) => return Ok(None),
    };
    let tangent = section.curve_types.contains(&TsectCurveType::Tangent);
    let patch = section
        .curve_types
        .contains(&TsectCurveType::RegionBoundary);
    if section.needs_more_intersections
        || patch
        || !tangent
        || places.len() != section.curves_3d.len()
    {
        return Ok(None);
    }
    let kept = separate_places(k, &heights, &places, &section.curve_types)?;
    let mut contacts: Vec<f64> = kept
        .iter()
        .filter_map(|&i| places.get(i))
        .copied()
        .collect();
    contacts.sort_by(f64::total_cmp);
    let Some(crossed) = heights.crossings(k, profile.min(), profile.max(), &contacts)? else {
        return Ok(None);
    };
    let crossing: Vec<bool> = kept
        .iter()
        .filter_map(|&i| places.get(i))
        .map(|t| crossed.contains(t))
        .collect();
    // from the profile to the middle of a crossing's ruling, which ends where the two faces do
    let Some((ruling, &place)) = kept
        .iter()
        .filter_map(|&i| section.curves_3d.get(i).zip(places.get(i)))
        .find(|(_, t)| crossed.contains(t))
    else {
        return Ok(None);
    };
    let whole = ruling.natural_interval();
    let middle = ruling.evaluate_point(k, 0.5 * (whole.min() + whole.max()))?;
    let along = middle - generator.evaluate_point(k, place)?;
    let mut ends = vec![profile.min()];
    ends.extend(contacts);
    ends.push(profile.max());
    let tolerance = approx_tol_3d.unwrap_or(EFF_ZERO_SQRT).max(EFF_ZERO_SQRT);
    let dips = dips_between(k, &generator, (&heights, plane), &ends, along, tolerance)?;
    let curves = section
        .curves_3d
        .into_iter()
        .zip(section.curve_types)
        .zip(section.deviations);
    let mut result = SurfaceIntersection::default();
    for (i, ((curve, kind), deviation)) in curves.enumerate() {
        if kept.contains(&i) {
            result.curves_3d.push(curve);
            result.curve_types.push(kind);
            result.deviations.push(deviation);
            result.surface1_uv_curves.push(None);
            result.surface2_uv_curves.push(None);
        }
    }
    Ok(Some(Rulings {
        section: result,
        crossing,
        dips,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vector3d::Vec3;

    /// The height profile over the plane z = 0 of one Bezier span with the control `heights`.
    fn over_the_plane(heights: &[f64]) -> HeightProfile {
        let degree = heights.len() - 1;
        let knots = [vec![0.0; degree + 1], vec![1.0; degree + 1]].concat();
        let net = Swept {
            along_u: false,
            degree,
            profile_knots: &knots,
            rows_at: (0.0, 1.0),
            profile: heights
                .iter()
                .enumerate()
                .map(|(i, &h)| CPoint::new(i as f64 / degree as f64, 0.0, h, NOW))
                .collect(),
            by: Point3::new(0.0, 1.0, 0.0),
        };
        let plane = Plane::from_normal(Point3::new(0.0, 0.0, 0.0), Vec3::Z);
        HeightProfile::new(&net, &plane).unwrap().unwrap()
    }

    /// The places kept of tangent solutions at `places`, for the profile of `heights`.
    fn kept(heights: &[f64], places: &[f64]) -> Vec<usize> {
        let profile = over_the_plane(heights);
        let types = vec![TsectCurveType::Tangent; places.len()];
        separate_places(&Kernel::default(), &profile, places, &types).unwrap()
    }

    /// The distance `|t - 1/2|^4` is convex, so between two solutions it is never above the
    /// larger of theirs: five solutions round 1/2 are one contact, and the one at 1/2 (height
    /// 0) stands for it. The same holds for `(t - 1/2)^5`, which crosses the plane there once.
    #[test]
    fn solutions_along_one_flat_contact_are_one_place() {
        let places = [0.48, 0.49, 0.5, 0.51, 0.52];
        let quartic = [1.0, -1.0, 1.0, -1.0, 1.0].map(|c| c / 16.0);
        assert_eq!(kept(&quartic, &places), [2]);
        let quintic = [-1.0, 1.0, -1.0, 1.0, -1.0, 1.0].map(|c| c / 32.0);
        assert_eq!(kept(&quintic, &places), [2]);
    }

    /// #38047's side. Its height's derivative is zero at t = 0.5162652 (height under 1e-16, the
    /// touch) and t = 0.5244860 (height 4.378e-7), and it falls through zero at t = 0.5286000,
    /// where the plate's side crosses the flat. All of that is within 1e-6 of the plane. The
    /// touch and the crossing stay two places, and a solution at the top between them is none.
    #[test]
    fn a_touch_and_the_crossing_past_it_stay_two_places() {
        let side = [
            0.222_057_139_112_311_42,
            -0.204_720_421_558_179_3,
            0.188_686_859_951_301_2,
            -0.173_861_061_390_861_08,
        ];
        let (touch, top, crossing) = (0.516_265_2, 0.524_486, 0.528_6);
        assert_eq!(kept(&side, &[touch, crossing]), [0, 1]);
        assert_eq!(kept(&side, &[touch, top, crossing]), [0, 2]);
        // both are all the contacts, and the touch alone is not: the crossing is missing
        assert!(holds(&side, &[touch, crossing]));
        assert!(!holds(&side, &[touch]));
        // and only the crossing is one
        let crossed = over_the_plane(&side)
            .crossings(&Kernel::default(), 0.0, 1.0, &[touch, crossing])
            .unwrap();
        assert_eq!(crossed, Some(vec![crossing]));
    }

    /// Whether `places` are all the contacts of the profile of `heights`, a true touch among them.
    fn holds(heights: &[f64], places: &[f64]) -> bool {
        let profile = over_the_plane(heights);
        profile
            .crossings(&Kernel::default(), 0.0, 1.0, places)
            .unwrap()
            .is_some()
    }

    /// `(t - 1/2)^2` touches the plane at 1/2, found from 0.4999 too. Raised or lowered by 4e-9 it
    /// misses the plane, or crosses it at `1/2 -+ sqrt(4e-9)`: neither is a touch, whether the
    /// solver gives one place for the two crossings or both.
    #[test]
    fn a_near_miss_is_no_touch() {
        let square = [0.25, -0.25, 0.25];
        assert!(holds(&square, &[0.5]));
        assert!(holds(&square, &[0.4999]));
        assert!(!holds(&square.map(|h| h + 4e-9), &[0.5]));
        let lowered = square.map(|h| h - 4e-9);
        let apart = 4e-9_f64.sqrt();
        assert!(!holds(&lowered, &[0.5]));
        assert!(!holds(&lowered, &[0.5 - apart, 0.5 + apart]));
    }

    /// A plate's side that dips through the plane twice close together, at 0.129579 and
    /// 0.130094, and again at 0.571944: between the first two it stands 1.09e-8 off the plane.
    /// One place for the first two, and the last, are not all the contacts.
    #[test]
    fn two_crossings_close_together_are_no_touch() {
        let side = [
            -0.003_574_078_158_874_046_4,
            0.016_860_693_794_891_597,
            -0.065_463_873_320_128_24,
            0.120_149_564_241_417_3,
        ];
        assert!(!holds(&side, &[0.129_84, 0.571_944]));
    }

    /// `t (t - 1/2) (t - 1)` meets the plane at 0, 1/2, and 1, and is farthest from it, by
    /// `sqrt(3) / 36`, at `1/2 -+ sqrt(3) / 6`. Read at 16 steps between two contacts, the farthest
    /// is within half a step of there, on the ruling's stretch the profile is moved to.
    #[test]
    fn the_dips_are_where_the_side_is_farthest_from_the_plane() {
        let heights = [0.0, 1.0 / 6.0, -1.0 / 6.0, 0.0];
        let profile = over_the_plane(&heights);
        let line = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(
                vec![
                    CPoint::new(0.0, 0.0, 0.0, NOW),
                    CPoint::new(1.0, 0.0, 0.0, NOW),
                ],
                1,
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        ));
        let along = Point3::new(0.0, 7.0, 0.0);
        // the line is 2 over this plane, so halfway to it is at -1
        let under = Plane::from_normal(Point3::new(0.0, 0.0, -2.0), Vec3::Z);
        let dips = dips_between(
            &Kernel::default(),
            &line,
            (&profile, &under),
            &[0.0, 0.5, 1.0],
            along,
            1e-6,
        )
        .unwrap();
        let far = 3.0_f64.sqrt();
        for (dip, at) in dips.iter().zip([0.5 - far / 6.0, 0.5 + far / 6.0]) {
            assert!((dip.at[0] - at).abs() <= 1.0 / 64.0, "{dip:?} against {at}");
            assert_eq!(dip.at[1], 7.0);
            assert_eq!(dip.middle, [dip.at[0], 7.0, -1.0]);
            assert!((dip.tolerances * 1e-6 - far / 36.0).abs() < 2e-3, "{dip:?}");
        }
        assert_eq!(dips.len(), 2);
    }
}
