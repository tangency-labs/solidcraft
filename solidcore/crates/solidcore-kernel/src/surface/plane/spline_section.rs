//! Plane sections of a loft between translated spline profiles. If each row has a constant signed
//! height and the heights have opposite signs, the plane equation on the net
//! is linear in the loft parameter and independent of the profile parameter.
//! The isocurve keeps the knots of the profile, including across joined spans.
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
use crate::geom::expansion as exact;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::approx_tol3d;
use crate::geom::vector3d::Point3;
use crate::kernel::{Dip, Kernel};
use crate::math::{det, EFF_ZERO, EFF_ZERO_SQRT};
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
    let clip = plane.clip_curve(
        k,
        plane_domain,
        &Curve::from(iso.curve),
        tolerance,
        ClipPurpose::Section,
    )?;
    if !clip.proper_crossings || clip.curves.is_empty() {
        return Ok(None);
    }
    let mut result = SurfaceIntersection::default();
    for curve in clip.curves {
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
    /// Whether that is the evaluation's error alone, and not a solve's tolerance.
    exact: bool,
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
            exact: true,
        }))
    }

    /// These heights read as a solve to `tolerance` reads them: two closer than that are not told
    /// apart.
    fn within(self, tolerance: f64) -> Self {
        Self {
            noise: self.noise.max(tolerance),
            exact: false,
            ..self
        }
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
    /// back, by a few nanometres has a turning point too, but not on the plane unless the heights
    /// are read within a tolerance.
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
    /// profile's order, are all its contacts with the plane between `start` and `end`; `None` if
    /// that is not shown (#38047, review). The profile must stay on one side of the plane between
    /// two neighbours, and where it is on the same side before and after a place, it must touch
    /// the plane there ([`Self::touches`]). Then no contact is missing. Read exactly, a true touch
    /// must be among them. A side that misses a touch by a few nanometres has none, or two
    /// crossings close together. Read within a tolerance ([`Self::within`]), that is one touch.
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
        Ok((touched || !self.exact).then_some(crossed))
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
/// Each line found belongs to the ruling nearest to it, unless the side leaves the plane between
/// the two (#39245), and a crossing with none is lost. What was found is never changed: where every
/// crossing has its line, the section stays as it is. A touch without one is not added, as the
/// wall is on the same side of the plane before and after it.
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
    if !readings.adds_wall_crossings() {
        return Ok(());
    }
    let Some(Rulings {
        section,
        crossing,
        places,
        wall,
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
    // where the profile is held to have contact, for the dips between
    let mut ends = places.clone();
    for (curve, kind) in found.curves_3d.iter().zip(&found.curve_types) {
        if *kind == TsectCurveType::Touching {
            continue; // a point is no line
        }
        let own = curve.natural_interval();
        let middle = curve.evaluate_point(k, 0.5 * (own.min() + own.max()))?;
        let nearest = lines
            .iter()
            .map(|(from, along)| (middle - *from).cross(*along).length())
            .enumerate()
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((i, _)) = nearest else {
            continue;
        };
        let (Some(&(_, along)), Some(&place)) = (lines.get(i), places.get(i)) else {
            continue;
        };
        // A side that comes near the plane without a contact has a line there too, and it is not
        // the line of a crossing the side goes away from the plane to reach (#39245).
        if let Some(at) = wall.place_of(k, middle, along, place, &places)? {
            let here = (at, wall.heights.gap(k, at)?);
            let there = (place, wall.heights.gap(k, place)?);
            if wall.heights.leaves_between(k, there, here)? {
                ends.push(at);
                continue;
            }
        }
        if let Some(own) = lost.get_mut(i) {
            *own = false;
        }
    }
    if !lost.contains(&true) {
        return Ok(());
    }
    let dips = wall.dips(k, plane, &ends)?;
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
    /// The profile's parameter at each ruling.
    places: Vec<f64>,
    wall: Wall,
}

/// The profile of a wall whose rulings run along a plane.
struct Wall {
    generator: Curve,
    /// Its heights over the plane, read as the contacts were ([`rulings`]).
    heights: HeightProfile,
    /// The stretch of the profile that is looked at.
    start: f64,
    end: f64,
    /// From the profile to the middle of the stretch of the rulings that lies on both faces.
    along: Point3,
    /// The unit a dip's depth is given in.
    tolerance: f64,
}

impl Wall {
    /// Where the wall is farthest from the plane between each two neighbours of `contacts` and
    /// the profile's ends.
    fn dips(&self, k: &Kernel, plane: &Plane, contacts: &[f64]) -> Result<Vec<Dip>> {
        let mut ends = contacts.to_vec();
        ends.extend([self.start, self.end]);
        ends.sort_by(f64::total_cmp);
        dips_between(
            k,
            &self.generator,
            (&self.heights, plane),
            &ends,
            self.along,
            self.tolerance,
        )
    }

    /// The profile's parameter at which its ruling, of unit direction `ruling`, goes by `point` of
    /// the wall, between `place`, whose ruling is the nearest to it of those at `places`, and the
    /// next of those (or the profile's end) on that side. `None` where it is on neither side.
    fn place_of(
        &self,
        k: &Kernel,
        point: Point3,
        ruling: Point3,
        place: f64,
        places: &[f64],
    ) -> Result<Option<f64>> {
        let across = |v: Point3| v - ruling * v.dot(ruling);
        let from = self.generator.evaluate_point(k, place)?;
        let to = across(point - from);
        let reach = to.dot(to);
        let passes = |t: f64| -> Result<bool> {
            Ok(across(self.generator.evaluate_point(k, t)? - from).dot(to) >= reach)
        };
        let below = places.iter().copied().filter(|&t| t < place);
        let above = places.iter().copied().filter(|&t| t > place);
        let sides = [
            below.fold(self.start, f64::max),
            above.fold(self.end, f64::min),
        ];
        for side in sides {
            if !passes(side)? {
                continue;
            }
            let (mut short, mut far) = (place, side);
            for _ in 0..PLACE_HALVINGS {
                let middle = 0.5 * (short + far);
                if passes(middle)? {
                    far = middle;
                } else {
                    short = middle;
                }
            }
            return Ok(Some(far));
        }
        Ok(None)
    }
}

/// Halvings of the stretch a line's place is searched on ([`Wall::place_of`]): they take it to the
/// rounding of its ends.
const PLACE_HALVINGS: usize = 52;

/// Points at which a profile's height is read between two contacts ([`dips_between`]).
const DIP_READINGS: u32 = 16;

/// Where the profile `generator` with the `heights` over `plane` is farthest from it between each two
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
/// are shown to be all of them ([`HeightProfile::crossings`]): exactly, with a true touch among
/// them, or else to the solve's own tolerance, at which a side that all but touches the plane, or
/// just dips through it and comes back, has one contact there (#39245).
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
    let Some(mut heights) = HeightProfile::new(&net, plane)? else {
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
    // the tolerance the profile was solved to (`SurfOfExtrusion::intersect_with_plane_on`)
    let solved_to = approx_tol_3d.map_or(EFF_ZERO_SQRT, |t| approx_tol3d(k, t).min(EFF_ZERO_SQRT));
    let mut read = contacts(k, &heights, &profile, &places, &section.curve_types)?;
    if read.is_none() {
        heights = heights.within(solved_to);
        read = contacts(k, &heights, &profile, &places, &section.curve_types)?;
    }
    let Some((kept, crossed)) = read else {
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
    let tolerance = approx_tol_3d.unwrap_or(EFF_ZERO_SQRT).max(EFF_ZERO_SQRT);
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
        places: kept
            .iter()
            .filter_map(|&i| places.get(i))
            .copied()
            .collect(),
        wall: Wall {
            generator,
            heights,
            start: profile.min(),
            end: profile.max(),
            along,
            tolerance,
        },
    }))
}

/// Which of the solutions at `places` are contacts of their own ([`separate_places`]), and the
/// places of those where the profile crosses the plane, if they are shown to be all its contacts
/// over `profile` ([`HeightProfile::crossings`]).
fn contacts(
    k: &Kernel,
    heights: &HeightProfile,
    profile: &Extent1d,
    places: &[f64],
    types: &[TsectCurveType],
) -> Result<Option<(Vec<usize>, Vec<f64>)>> {
    let kept = separate_places(k, heights, places, types)?;
    let mut at: Vec<f64> = kept
        .iter()
        .filter_map(|&i| places.get(i))
        .copied()
        .collect();
    at.sort_by(f64::total_cmp);
    let crossed = heights.crossings(k, profile.min(), profile.max(), &at)?;
    Ok(crossed.map(|crossed| (kept, crossed)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vector3d::Vec3;
    use crate::kernel::{AddedCrossings, ContactReadings};
    use crate::nurbs::srf_basic::Surface as NurbSurface;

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

    /// Adds what the general intersector lost of the wall over 0 <= y <= 8 whose side is the cubic with
    /// the control `heights` over z = 0, `long` long in x, where it found one line at each x of
    /// `found`. Gives the x of all its lines then, and the dips noted.
    fn added(
        long: f64,
        heights: &[f64; 4],
        found: &[f64],
        from: &AddedCrossings,
    ) -> (Vec<f64>, Vec<Dip>) {
        let mut k = Kernel::default();
        k.set_contact_readings(ContactReadings::default().with_crossings(from));
        let at = |x: f64, y: f64, z: f64| CPoint::new(x, y, z, 1.0);
        let net = heights
            .iter()
            .enumerate()
            .map(|(i, &h)| {
                let x = long * (i as f64 / 3.0);
                vec![at(x, 0.0, h), at(x, 8.0, h)]
            })
            .collect();
        let profile_knots = [[0.0; 4], [1.0; 4]].concat();
        let net = NurbSurface::new(net, 3, 1, profile_knots, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        let wall = BSplineSurface::from_nurb(net, false);
        let mut section = SurfaceIntersection::default();
        for &x in found {
            let ends = vec![at(x, 0.0, 0.0), at(x, 8.0, 0.0)];
            let line = NurbCurve::new(ends, 1, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
            section
                .curves_3d
                .push(Curve::from(BSplineCurve::from_nurb(line, 3, false)));
            section.curve_types.push(TsectCurveType::Tangent);
            section.deviations.push(0.0);
        }
        add_lost_crossings(
            &k,
            &wall,
            &wall.natural_uv_domain(),
            &Plane::from_normal(Point3::new(0.0, 0.0, 0.0), Vec3::Z),
            &Extent2d::from_bounds(-1e3, -1e3, 1e3, 1e3),
            Some(1e-6),
            &mut section,
        )
        .unwrap();
        let x_of = |c: &Curve| c.evaluate_point(&k, c.natural_interval().min()).unwrap().x;
        (section.curves_3d.iter().map(x_of).collect(), from.dips())
    }

    /// The sides of #39245, whose crossing was lost beside a line where the side only comes near the
    /// plane. The first stays 5.5e-7 above it at x = 2.006, rises to 7.76e-4 at 2.943 and crosses at
    /// 3.411312. The second crosses at 28.848091, dips to 6.92e-4 at 32.793 and comes back to
    /// 2.5e-8 above the plane at 40.684. Lowered by 3e-6, it has no contact there at all, and
    /// crosses at 28.840493. (Roots and extrema of the cubics, by bisection.)
    #[test]
    fn a_crossing_lost_beside_a_near_touch_is_added() {
        let first = [
            0.025930888245370324,
            -0.05899619708643422,
            0.12718697783578214,
            -0.24998393720301726,
        ];
        let second = [
            0.13442185661699604,
            -0.04961669600586649,
            0.014667121207964734,
            -0.003922896425937572,
        ];
        let lowered = second.map(|h| h - 3e-6);
        for (long, side, near, crossing, dip) in [
            (7.616664729357035, first, 2.006301, 3.411312, (2.943, 776.0)),
            (
                48.99962943197703,
                second,
                40.683973,
                28.848091,
                (32.793, 691.5),
            ),
            (
                48.99962943197703,
                lowered,
                40.683973,
                28.840493,
                (32.793, 694.5),
            ),
        ] {
            let (lines, dips) = added(long, &side, &[near], &AddedCrossings::default());
            assert_eq!(lines.len(), 2, "{lines:?}");
            assert!((lines[1] - crossing).abs() < 1e-5, "{lines:?}");
            // the gap between the two is one of the places a result is held against
            let (at, deep) = dip;
            let gap = |d: &Dip| {
                (d.at[0] - at).abs() < 0.03 * long && (d.tolerances - deep).abs() < 0.02 * deep
            };
            assert!(dips.iter().any(gap), "{dips:?}");
            let halfway = |d: &Dip| (d.middle[2] - 0.5 * d.at[2]).abs() < 1e-12;
            assert!(dips.iter().all(halfway), "{dips:?}");

            // with its line there, or with the walls' crossings left out, nothing is added
            let (lines, _) = added(long, &side, &[near, crossing], &AddedCrossings::default());
            assert_eq!(lines, [near, crossing]);
            let (lines, dips) = added(long, &side, &[near], &AddedCrossings::walls_left_out());
            assert_eq!((lines, dips), (vec![near], vec![]));
        }
    }
}
