//! Plane sections of a loft between translated spline profiles. If each row has a constant signed
//! height and the heights have opposite signs, the plane equation on the net
//! is linear in the loft parameter and independent of the profile parameter.
//! The isocurve keeps the knots of the profile, including across joined spans. Where two
//! breaks of the profile are so close that the piece between them is shorter than a curve can be,
//! that piece is left out ([`without_short_pieces`]) and the rest stays the profile's own.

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

/// An isocurve and the pieces of it that are too short to be curves.
enum Pieces {
    /// It has none, or one between two breaks that turn a corner together: nothing better than the
    /// curve as it is.
    Own,
    /// The curve without them, and how far it is from the isocurve at most.
    LeftOut(Box<BSplineCurve>, f64),
    /// One that does not lie between two full breaks: only a trace can do without it.
    Other,
}

/// `curve` without its pieces too short to be curves. Each lies between two full breaks (knots as
/// often as the degree), a hair apart. The piece after it then starts at the first break, at that
/// one's parameter and point; every other knot and control point stays, so a cut clear of the
/// breaks meets the isocurve itself.
///
/// How far that moves the curve, at most: the distance between the two points, and for each of the
/// `degree` copies of the knot its step times the longest leg of the control polygon there over the
/// knots a leg spans, which bounds how fast a point moves with a knot.
fn without_short_pieces(curve: &BSplineCurve) -> Result<Pieces> {
    let Some(nurb) = curve.gw_nurb() else {
        return Ok(Pieces::Own);
    };
    let degree = nurb.degree();
    let (mut points, mut knots) = (nurb.cpts().to_vec(), nurb.knots().to_vec());
    let mut moved = 0.0;
    let mut shortened = false;
    while let Some(first) = short_piece(&points, &knots, degree) {
        // the piece's control points are `first..=last`, its knots `last` and `last + 1`
        let last = first + degree;
        let at = |i: usize| points.get(i).map(|p| p.to_euclid());
        let (Some(&start), Some(&end), Some(&next)) = (
            knots.get(last),
            knots.get(last + 1),
            knots.get(last + 1 + degree),
        ) else {
            return Ok(Pieces::Other);
        };
        let breaks_before = knots.get(first).is_some_and(|&t| t < start)
            && knots
                .get(first + 1..=last)
                .is_some_and(|copies| copies.iter().all(|&t| t == start));
        let breaks_after = next > end
            && knots
                .get(last + 1..=last + degree)
                .is_some_and(|copies| copies.iter().all(|&t| t == end));
        if !(breaks_before && breaks_after) {
            return Ok(Pieces::Other);
        }
        let (Some(before), Some(from), Some(to), Some(after)) = (
            first.checked_sub(1).and_then(at),
            at(first),
            at(last),
            at(last + 1),
        ) else {
            return Ok(Pieces::Other);
        };
        let straight = match ((from - before).unitize(), (after - from).unitize()) {
            (Ok(arriving), Ok(leaving)) => arriving.dot(leaving) > COSINE_TOL,
            _ => false,
        };
        if !straight {
            return Ok(Pieces::Own);
        }
        let mut longest = from.distance(after);
        for i in last..last + degree {
            if let (Some(p), Some(q)) = (at(i), at(i + 1)) {
                longest = longest.max(p.distance(q));
            }
        }
        let step = longest / (next - end) * (end - start);
        moved += from.distance(to) + (0..degree).map(|_| step).sum::<f64>();
        points = points
            .into_iter()
            .enumerate()
            .filter_map(|(i, p)| (i <= first || i > last).then_some(p))
            .collect();
        knots = knots
            .into_iter()
            .enumerate()
            .filter_map(|(i, t)| (i <= last || i > last + degree).then_some(t))
            .collect();
        shortened = true;
    }
    if !shortened {
        return Ok(Pieces::Own);
    }
    let nurb = NurbCurve::new(points, degree, knots)?;
    let curve = BSplineCurve::from_nurb(nurb, 3, false);
    Ok(Pieces::LeftOut(Box::new(curve), moved))
}

/// The first control point of the first knot span whose control points all lie within
/// [`PIECE_TOL`] of it.
fn short_piece(points: &[CPoint], knots: &[f64], degree: usize) -> Option<usize> {
    (0..points.len()).find(|&first| {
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
    let pieces = without_short_pieces(&iso.curve)?;
    let traced = matches!(pieces, Pieces::Other);
    let (wall, moved) = match pieces {
        Pieces::LeftOut(curve, moved) => (*curve, moved),
        Pieces::Own | Pieces::Other => (iso.curve, 0.0),
    };
    let clip = plane.clip_curve(
        k,
        plane_domain,
        &Curve::from(wall),
        tolerance,
        ClipPurpose::Section,
    )?;
    if !clip.proper_crossings || clip.curves.is_empty() {
        return Ok(None);
    }
    let mut result = SurfaceIntersection::default();
    for curve in clip.curves {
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
            .map(|gap| gap + moved)
            .filter(|&gap| gap <= tolerance)
        else {
            return Ok(None);
        };
        let kind = if curve.is_degenerate(k, EFF_ZERO, None)? {
            TsectCurveType::Touching
        } else {
            TsectCurveType::Crossing
        };
        let (uv1, uv2) = if multi_span {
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
