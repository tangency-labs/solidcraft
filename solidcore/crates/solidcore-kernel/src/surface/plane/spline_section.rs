//! Plane sections of a loft between translated spline profiles. If each row has a constant signed
//! height and the heights have opposite signs, the plane equation on the net
//! is linear in the loft parameter and independent of the profile parameter.
//! The isocurve keeps the knots of the profile, including across joined spans. Where two
//! breaks of the profile are so close that the piece between them is shorter than a curve can be,
//! that piece is left out ([`without_short_pieces`]) and the section is the profile's own curve
//! before it and its own curve after it.

use super::p2::ClipPurpose;
use super::Plane;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::expansion as exact;
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::ZONE_TOL_3D;
use crate::geom::vector3d::Point3;
use crate::kernel::Kernel;
use crate::math::EFF_ZERO;
use crate::nurbs::b_spline_curve::p3::COSINE_TOL;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::{BSplineSurface, IsoCurveOptions, SurfParamType};
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::nurbs::srf_basic::Direction;
use crate::surface::surface::p2::{SurfaceIntersection, TsectCurveType};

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

fn iso_parameter(spline: &BSplineSurface, plane: &Plane) -> Option<(SurfParamType, f64, bool)> {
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
    for row in 0..rows {
        let h_row = heights.get(row)?;
        let shift = displacement(at(row, 0)?, at(row + 1, 0)?);
        for i in 1..=last {
            let p = at(row, i)?;
            let q = at(row + 1, i)?;
            if (q.w != NOW && q.w != 1.0)
                || q.z == NOZ
                || !exact::is_zero(&exact::sub(&height(plane, p)?, h_row))
                || !displacement(p, q)
                    .iter()
                    .zip(&shift)
                    .all(|(delta, reference)| exact::is_zero(&exact::sub(delta, reference)))
            {
                return None;
            }
        }
    }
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
            return (k0 > lo && k0 < hi).then_some((direction, k0, multi_span));
        }
        if sa * sb == -1 {
            let fraction = exact::to_f64(a) / exact::to_f64(&exact::sub(a, b));
            let t = (k1 - k0).mul_add(fraction, k0);
            return (t > k0 && t < k1).then_some((direction, t, multi_span));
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

pub(crate) fn intersect(
    k: &Kernel,
    spline: &BSplineSurface,
    domain: &Extent2d,
    plane: &Plane,
    plane_domain: &Extent2d,
    tolerance: f64,
) -> Result<Option<SurfaceIntersection>> {
    let Some((direction, t, multi_span)) = iso_parameter(spline, plane) else {
        return Ok(None);
    };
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
    Ok(Some(result))
}
