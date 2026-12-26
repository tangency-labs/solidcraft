//! Not upstream (solidcore#3776): a mate's intersection curves run straight through the points
//! where its two offsets touch.
//!
//! The two faces of an edge can be tangent at one of its ends although they cross along it: two
//! walls of a loft at a corner of its rim (both have the rim's tangent and the edge's there), or
//! a wall and the cylinder whose rim it runs out to, where the rim turns from convex to concave.
//! Moved by the one distance `d`, both faces still touch there, at `Q = V + d n`, and their
//! offsets' intersection crosses itself at `Q`. The edge's offset is one line through it, which
//! runs on past `Q` where the third face's offset cuts it later.
//!
//! The intersection splits its curves at `Q` and [`super::join_through_tangent_points`] joins
//! the pieces that continue one another there, by their end tangents. The end tangents do not
//! tell the branches apart: `n1 x n2` vanishes at `Q`, and a trace that turned there from one
//! branch onto another keeps one tangent for both its pieces, a hook over their last 1e-5 or
//! so. They were joined again, with the turn in between, and the piece the edge runs on along
//! was left over. At the loft corner of solidcore#3776 the walls' offset edge so turned by 25
//! degrees and ended 1.1 mm beside the corner the other two edges have, all three within
//! tolerance of the faces they lie on.
//!
//! A trace that turned beside `Q` without a split passes it by a little more than its own
//! tolerance.
//!
//! The same happens along an edge, at a point where its faces turn from meeting convexly to
//! meeting concavely ([`OffsetGeometryCreation::contacts_along`], solidcraft#37302): two sides of
//! a loft from a section with a corner to a smooth one. Their normals agree there, so their
//! offsets touch.
//!
//! So each curve through `Q` is read clear of it: from a station on it one span, a parabola
//! with the station's point and tangent, runs to `Q`, the longest of a halving run that is
//! proved within the edge's tolerance of both surfaces over its length, and its image in each
//! surface's parameters within it of the span at every parameter. A curve whose two
//! halves do not run straight on is cut at `Q`, one that ends there with another tangent than
//! its span's is given the span, and the pieces are joined again by these tangents.

use super::{
    b_spline_part, contains, dangling, det, distance, edgeuse_normalized_evaluate,
    join_through_tangent_points, max2, surface_of, BSplineCurve, ClassObject, Curve, CurveKind,
    Extent1d, Extent2d, Kernel, NoObject, OffsetBrep, OffsetExecutive, OffsetGeometryCreation,
    OrientType, Point2, Point3, Result, Side, SolutionObject, SolverOperation, Surface,
    SurfaceIntersection, SurfaceKind, Vec3, OP_MATE, PI,
};
use crate::nurbs::b_spline_curve::{BSplineCurveForm, CanonicalData, KnotType};
use crate::query::curve_surface_gap::curve_surface_gap_bound_within;
use crate::surface::surface::exact_pieces::{certified_lift, common_trim_interval, trim_unsnapped};

/// The longest end span tried, as a share of the half's chord.
const LONGEST: f64 = 0.25;

/// The shortest end span tried, in tolerances or, if more, in the curve's distances from the
/// point: nearer, the curve's tangent is the hook's, or has turned. A half no longer than that
/// is none.
const SHORTEST: f64 = 4.0;

/// The fraction of the tolerance below which the bound on the end span's distance from a
/// surface stops tightening.
const BOUND_FLOOR: f64 = 1.0e-2;

/// The steps along an edge between which its faces' turn is looked for
/// ([`OffsetGeometryCreation::contacts_along`]).
const STATIONS: u32 = 32;

/// The halvings of the station's parameter: past a double's digits.
const HALVINGS: usize = 60;

/// An intersection curve in 3D and in each surface's parameters, on one interval.
type Curves = [Curve; 3];

/// The two surfaces of the mate, each with its domain.
type Supports<'a> = [(&'a Surface, &'a Extent2d); 2];

impl OffsetGeometryCreation {
    /// The points where the offsets of the faces of `edgeuses` touch at an end of their edge:
    /// the images `V + d n(V)` of its ends that both faces have within `tol`. None for an edge
    /// the faces are tangent along, where the offsets touch all along it; none in a local
    /// operation, whose faces move by their own distances, nor beside a face the shell keeps
    /// unmoved.
    ///
    /// # Errors
    ///
    /// Those of the topology queries and of [`Self::offset_vertex_image`].
    pub(super) fn contacts_at_ends<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        [a, b]: [O; 2],
        tol: f64,
    ) -> Result<Vec<Point3>> {
        let mut contacts = Vec::new();
        if executive.is_local_operation() {
            return Ok(contacts);
        }
        let unmoved = executive.shell_faces();
        for eu in [a, b] {
            if brep
                .edgeuse_face(eu)?
                .is_none_or(|face| contains(&unmoved, &face))
            {
                return Ok(contacts);
            }
        }
        let start = brep.edgeuse_vertex(a)?;
        let end = match (brep.edgeuse_edge(a)?, start) {
            (Some(edge), Some(start)) => brep.edge_other_vertex(edge, start)?,
            _ => None,
        };
        for vertex in [start, end].into_iter().flatten() {
            let on_a = self.offset_vertex_image(k, brep, a, vertex)?;
            let on_b = self.offset_vertex_image(k, brep, b, vertex)?;
            if distance(on_a, on_b) <= tol {
                contacts.push(on_a + (on_b - on_a) * 0.5);
            }
        }
        if !contacts.is_empty()
            && brep.edgeuse_is_tangent_sector(k, a, self.tangency_tol_degrees())?
        {
            contacts.clear();
        }
        Ok(contacts)
    }
}

impl OffsetGeometryCreation {
    /// The points where the offsets of the faces of `edgeuses` touch between the ends of their
    /// edge: `p + d n` for each point `p` of it where the faces, meeting at an angle on both
    /// sides, turn from convex to concave, their normals agreeing in `n`. An angle counts where
    /// the offsets of the edge, one by each face's normal, lie more than `tol` apart: below that
    /// the faces are tangent and the sign of their turn is rounding. None in a local operation,
    /// nor beside a face the shell keeps unmoved ([`Self::contacts_at_ends`]).
    ///
    /// # Errors
    ///
    /// Those of the topology queries and of [`Self::edge_point_and_offset_normal`].
    pub(super) fn contacts_along<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        [a, b]: [O; 2],
        tol: f64,
    ) -> Result<Vec<Point3>> {
        let mut contacts = Vec::new();
        if executive.is_local_operation() {
            return Ok(contacts);
        }
        let unmoved = executive.shell_faces();
        let mut flat = true;
        for eu in [a, b] {
            let Some(face) = brep.edgeuse_face(eu)? else {
                return Ok(contacts);
            };
            if contains(&unmoved, &face) {
                return Ok(contacts);
            }
            let Some(surface) = brep.face_surface(face)? else {
                return Ok(contacts);
            };
            flat &= matches!(surface_of(brep, surface)?.kind(), SurfaceKind::Plane(_));
        }
        if flat {
            return Ok(contacts);
        }
        // whether the second use runs the other way
        let start = edgeuse_normalized_evaluate(k, brep, a, 0.0, false, false, true)?;
        let same = edgeuse_normalized_evaluate(k, brep, b, 0.0, false, false, true)?;
        let other = edgeuse_normalized_evaluate(k, brep, b, 1.0, false, false, true)?;
        let back = distance(start, other) < distance(start, same);
        let mut read = |at: f64| -> Result<[(Point3, Vec3); 2]> {
            let there = if back { 1.0 - at } else { at };
            Ok([
                Self::edge_point_and_offset_normal(k, brep, a, at)?,
                Self::edge_point_and_offset_normal(k, brep, b, there)?,
            ])
        };
        let turn = |[(_, n1), (_, n2)]: &[(Point3, Vec3); 2]| n1.cross(*n2);

        // the stretches along which the faces turn one way, by the most they do
        let mut stretches: Vec<Stretch> = Vec::new();
        for i in 0..=STATIONS {
            k.check_cancelled(OP_MATE)?;
            let at = f64::from(i) / f64::from(STATIONS);
            let now = turn(&read(at)?);
            if !now.length().is_finite() {
                return Ok(contacts);
            }
            // (within the tolerance the sign says nothing: the last angle holds on)
            if now.length() * self.offset_distance.abs() <= tol {
                continue;
            }
            match stretches.last_mut() {
                Some(s) if s.turn.dot(now) > 0.0 => {
                    s.to = at;
                    s.turn = now;
                }
                _ => stretches.push(Stretch {
                    from: at,
                    to: at,
                    turn: now,
                }),
            }
        }
        for pair in stretches.windows(2) {
            let [before, after] = pair else {
                continue;
            };
            let (mut lo, mut hi) = (before.to, after.from);
            for _ in 0..HALVINGS {
                let mid = 0.5 * (lo + hi);
                if turn(&read(mid)?).dot(before.turn) > 0.0 {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            let [(p1, n1), (p2, n2)] = read(0.5 * (lo + hi))?;
            let on_a = p1 + n1 * self.offset_distance;
            let on_b = p2 + n2 * self.offset_distance;
            if distance(on_a, on_b) <= tol {
                contacts.push(on_a + (on_b - on_a) * 0.5);
            }
        }
        Ok(contacts)
    }

    /// The point of the edge of `edgeuse` at the normalised parameter `at`, and the unit normal
    /// of that use's face there, turned the way the face is offset.
    ///
    /// # Errors
    ///
    /// Those of the topology queries and of the evaluations.
    fn edge_point_and_offset_normal<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        edgeuse: O,
        at: f64,
    ) -> Result<(Point3, Vec3)> {
        let faceuse = brep
            .edgeuse_faceuse(edgeuse)?
            .ok_or(dangling("edge use without face use"))?;
        let sign = if brep.faceuse_orientation(faceuse)? == OrientType::Opposite {
            -1.0
        } else {
            1.0
        };
        let point = edgeuse_normalized_evaluate(k, brep, edgeuse, at, false, false, true)?;
        let uv = edgeuse_normalized_evaluate(k, brep, edgeuse, at, true, false, true)?;
        let face = brep
            .edgeuse_face(edgeuse)?
            .ok_or(dangling("edge use without face"))?;
        let surface = brep
            .face_surface(face)?
            .ok_or(dangling("face without surface"))?;
        let normal = surface_of(brep, surface)?.evaluate_normal(
            k,
            Point2::new(uv.x, uv.y),
            Side::Right,
            Side::Right,
        )?;
        Ok((point, normal * sign))
    }
}

/// A stretch of an edge along which its two faces turn one way.
struct Stretch {
    /// The first and the last station on it.
    from: f64,
    to: f64,
    /// The cross product of the faces' normals at the last one.
    turn: Vec3,
}

/// The value of a step of this module, `None` where it failed: the mate then goes on with the
/// intersection as it was found. Cancellation and a defect (the kernel's fault,
/// [`crate::error::SolidError::is_defect`]) are passed on.
pub(super) fn as_found_unless_defect<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Err(e) if e.is_cancelled() || e.is_defect() => Err(e),
        r => Ok(r.ok()),
    }
}

/// The curves of `found`, the intersection of the `supports`, each run straight through every
/// one of the `contacts` that it meets, or cut there (see the module docs). A curve whose spans
/// to a point are not proved is left as it is: it does not meet it.
///
/// `None` where nothing is cut, or where more curves end at the contacts than in `found`: a cut
/// at a turn gives two halves that each run on along another curve, so one whose halves are
/// left over was no turn (the spans' directions at the point are only as good as the spans).
///
/// # Errors
///
/// Those of the evaluations, the drops, the trims and the joins.
pub(super) fn run_through_contacts(
    k: &Kernel,
    found: &SurfaceIntersection,
    supports: Supports<'_>,
    contacts: &[Point3],
    tol: f64,
    tangency_tol_radians: f64,
) -> Result<Option<SurfaceIntersection>> {
    let mut ssi = found.clone();
    let sine = det::sin(tangency_tol_radians.abs().min(PI / 2.0));
    let mut cut = false;
    for &contact in contacts {
        for piece in 0..ssi.curves_3d.len() {
            k.check_cancelled(OP_MATE)?;
            let Some((halves, moved)) = halves_to(k, &ssi, piece, supports, contact, tol, sine)?
            else {
                continue;
            };
            cut = true;
            let kind = ssi.curve_types.get(piece).copied();
            let deviation = max2(ssi.deviations.get(piece).copied().unwrap_or(0.0), moved);
            for (i, [c3, uv1, uv2]) in halves.into_iter().enumerate() {
                let at = if i == 0 { piece } else { ssi.curves_3d.len() };
                put(&mut ssi.curves_3d, at, c3);
                put(&mut ssi.surface1_uv_curves, at, Some(uv1));
                put(&mut ssi.surface2_uv_curves, at, Some(uv2));
                put(&mut ssi.deviations, at, deviation);
                if let Some(kind) = kind {
                    put(&mut ssi.curve_types, at, kind);
                }
            }
        }
    }
    if !cut {
        return Ok(None);
    }
    let [(s1, _), (s2, _)] = supports;
    join_through_tangent_points(k, &mut ssi, [s1, s2], tol, tangency_tol_radians)?;
    let left_over = ends_at(k, &ssi, contacts, tol)? > ends_at(k, found, contacts, tol)?;
    Ok((!left_over).then_some(ssi))
}

/// How many ends of the curves of `ssi` are at one of the `contacts`, within `tol`.
///
/// # Errors
///
/// Those of the evaluations.
fn ends_at(k: &Kernel, ssi: &SurfaceIntersection, contacts: &[Point3], tol: f64) -> Result<usize> {
    let mut count = 0;
    for curve in &ssi.curves_3d {
        let ivl = curve.natural_interval();
        for t in [ivl.min(), ivl.max()] {
            let end = curve.evaluate_point(k, t)?;
            count += usize::from(contacts.iter().any(|&q| distance(end, q) <= tol));
        }
    }
    Ok(count)
}

/// `value` in place of `list`'s entry `at`, or after its last.
fn put<T>(list: &mut Vec<T>, at: usize, value: T) {
    match list.get_mut(at) {
        Some(slot) => *slot = value,
        None => list.push(value),
    }
}

/// The halves of curve `piece` of `ssi` cut where it is nearest `contact`, each run to it, and
/// the bound on their end spans' distance from the `supports`. `None` for an exact curve, for
/// one that runs through the point, or ends at it, along its spans' tangents (within `sine`),
/// and where a span is not proved: the curve does not meet the point.
///
/// # Errors
///
/// Those of the evaluations, the drops and the trims.
fn halves_to(
    k: &Kernel,
    ssi: &SurfaceIntersection,
    piece: usize,
    supports: Supports<'_>,
    contact: Point3,
    tol: f64,
    sine: f64,
) -> Result<Option<(Vec<Curves>, f64)>> {
    let (Some(c3), Some(Some(uv1)), Some(Some(uv2))) = (
        ssi.curves_3d.get(piece),
        ssi.surface1_uv_curves.get(piece),
        ssi.surface2_uv_curves.get(piece),
    ) else {
        return Ok(None);
    };
    let curves = [c3, uv1, uv2];
    if curves
        .iter()
        .any(|c| !matches!(c.kind(), CurveKind::BSpline(_)))
    {
        return Ok(None);
    }
    let whole = c3.natural_interval();
    let nearest = c3.drop_point(
        k,
        &whole,
        contact,
        None,
        tol,
        None,
        SolverOperation::Minimize,
    )?;
    if !nearest.success {
        return Ok(None);
    }
    let at = nearest.parameter;
    let miss = distance(c3.evaluate_point(k, at)?, contact);
    if miss.is_nan() {
        return Ok(None);
    }
    let clear = SHORTEST * max2(miss, tol);
    let mut halves = Vec::new();
    // the way each half runs on past the point, and the curve's own at the end that is there
    let mut onward = Vec::new();
    let mut worst = 0.0;
    for far in [whole.min(), whole.max()] {
        let chord = distance(c3.evaluate_point(k, far)?, contact);
        if chord <= clear {
            continue;
        }
        let mut reach = LONGEST * chord;
        let mut made = None;
        while made.is_none() && reach > clear {
            k.check_cancelled(OP_MATE)?;
            made = half_to(k, curves, supports, [at, far], contact, reach, tol)?;
            reach *= 0.5;
        }
        let Some((half, gap, direction)) = made else {
            return Ok(None);
        };
        halves.push(half);
        onward.push(direction);
        worst = max2(worst, gap);
    }
    let straight = match *onward.as_slice() {
        [a, b] => runs_on(a, b, sine),
        // it ends there
        [a] if miss <= tol => {
            let last = at > whole.mid();
            let end = if last { whole.max() } else { whole.min() };
            let tangent = c3.evaluate(k, end, 1, last, true)?;
            tangent
                .get(1)
                .is_some_and(|&d| runs_on(a, if last { -d } else { d }, sine))
        }
        _ => true,
    };
    Ok((!straight).then_some((halves, worst)))
}

/// Whether the directions `a` and `b`, each out of a curve's end, are opposite within `sine`:
/// the one curve runs on along the other.
fn runs_on(a: Vec3, b: Vec3, sine: f64) -> bool {
    match (a.unitize(), b.unitize()) {
        (Ok(a), Ok(b)) => a.dot(b) < 0.0 && a.cross(b).length() <= sine,
        _ => false,
    }
}

/// `curves` from their parameter `far` towards `near` as far as `reach` from `contact`, and from
/// there on one span to it: a parabola in 3D with the curve's point and tangent there, dropped
/// onto each surface for the UV curves; with the bound proved on the span's distance from both
/// `supports` and from its UV curves' images there, parameter by parameter, and the direction it
/// runs on in past the point. `None` where that is not proved within `tol`.
///
/// # Errors
///
/// Those of the evaluations, the drops and the trims.
fn half_to(
    k: &Kernel,
    curves: [&Curve; 3],
    supports: Supports<'_>,
    [mut near, mut far]: [f64; 2],
    contact: Point3,
    reach: f64,
    tol: f64,
) -> Result<Option<(Curves, f64, Vec3)>> {
    let [c3, ..] = curves;
    let at_start = near < far;
    let end = far;
    for _ in 0..HALVINGS {
        let t = 0.5 * (near + far);
        if distance(c3.evaluate_point(k, t)?, contact) <= reach {
            near = t;
        } else {
            far = t;
        }
    }
    let kept = common_trim_interval(
        k,
        &curves,
        Extent1d::from_min_max(far.min(end), far.max(end)),
        OP_MATE,
    )?;
    let mut rests = Vec::with_capacity(3);
    for curve in curves {
        let mut rest = curve.clone();
        trim_unsnapped(k, &mut rest, kept, OP_MATE)?;
        rests.push(rest);
    }

    // the span, run as the curve does
    let station = if at_start { kept.min() } else { kept.max() };
    let jet = c3.evaluate(k, station, 1, !at_start, true)?;
    let (Some(&p), Some(&d)) = (jet.first(), jet.get(1)) else {
        return Ok(None);
    };
    let h = distance(p, contact) / d.length();
    if !(h.is_finite() && h > 0.0) {
        return Ok(None);
    }
    // a parabola's middle pole is where its end tangents meet
    let middle = p + d * if at_start { -0.5 * h } else { 0.5 * h };
    let points = if at_start {
        [contact, middle, p]
    } else {
        [p, middle, contact]
    };
    let arc = BSplineCurve::create_canonical(&CanonicalData {
        dim: 3,
        degree: 2,
        control_points: &points,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &[3, 3],
        knots: &[0.0, h],
        knot_type: KnotType::Unspecified,
        weights: None,
        trim: None,
    })?;
    // proved within the tolerance of both surfaces over its whole length
    let mut worst = 0.0;
    for (surface, domain) in supports {
        let gap = curve_surface_gap_bound_within(
            k,
            surface,
            domain,
            &arc,
            [0.0, h],
            BOUND_FLOOR * tol,
            [tol, tol],
            true,
        )?;
        match gap {
            Some(gap) if gap <= tol => worst = max2(worst, gap),
            _ => return Ok(None),
        }
    }
    let span = Curve::from(arc);
    let mut spans = vec![span.clone()];
    for (surface, domain) in supports {
        let dropped = as_found_unless_defect(surface.drop_curve::<NoObject>(
            k,
            domain,
            &span,
            &span.natural_interval(),
            tol,
            true,
            None,
            true,
        ))?;
        let Some(dropped) = dropped else {
            return Ok(None);
        };
        // near enough to the surface, and the UV curve's image near enough to the span
        let on_surface = dropped.max_drop_to_surf <= tol && dropped.max_approx_dev <= tol;
        let mut uv_curves = dropped.uv_curves.into_iter();
        let (Some(uv), None, true) = (uv_curves.next(), uv_curves.next(), on_surface) else {
            return Ok(None);
        };
        spans.push(uv);
    }

    // the three curves joined alike, and where the span lies in the 3D one
    let mut joined = Vec::with_capacity(3);
    let mut span_at = None;
    for (rest, span) in rests.iter().zip(&spans) {
        let (Some(rest), Some(span)) = (b_spline_part(rest)?, b_spline_part(span)?) else {
            return Ok(None);
        };
        let mut segments = if at_start { [span, rest] } else { [rest, span] };
        let made = BSplineCurve::create_by_joining_with_breaks(&mut segments, None);
        let Some((curve, breaks)) = as_found_unless_defect(made)? else {
            return Ok(None);
        };
        let [first, seam, last] = breaks[..] else {
            return Ok(None);
        };
        let (from, to) = if at_start {
            (first, seam)
        } else {
            (seam, last)
        };
        span_at.get_or_insert_with(|| Extent1d::from_min_max(from, to));
        joined.push(Curve::from(curve));
    }
    let (Ok(half), Some(span_at)) = (<Curves>::try_from(joined), span_at) else {
        return Ok(None);
    };
    // The drop measured its UV curves at samples: their images are proved here, as they are
    // joined, against the 3D curve at the same parameters.
    let [c3, uv1, uv2] = &half;
    for ((surface, _), uv) in supports.into_iter().zip([uv1, uv2]) {
        let lift = certified_lift(k, surface, uv, c3, span_at, tol);
        let Some(lift) = as_found_unless_defect(lift)? else {
            return Ok(None);
        };
        worst = max2(worst, lift);
    }
    Ok(Some((half, worst, contact - middle)))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::CPoint;
    use crate::surface::surface::p2::TsectCurveType;

    /// The polyline through `points` as a B-spline of degree 1, its knots at 0, 1, 2, ...
    fn polyline(dim: u64, points: &[Point3]) -> Curve {
        let last = points.len() - 1;
        let poles: Vec<CPoint> = points
            .iter()
            .map(|p| CPoint::new(p.x, p.y, p.z, 1.0))
            .collect();
        let mut knots = vec![0.0];
        knots.extend((0..=last).map(|i| i as f64));
        knots.push(last as f64);
        Curve::from(BSplineCurve::from_data(dim, last, last + 2, 1, &poles, &knots).unwrap())
    }

    /// The saddle `z = x y` and the plane `z = 0` touch at the origin, where their
    /// intersection's lines `y = 0` and `x = 0` cross. A curve that comes in on the one and
    /// leaves on the other is cut there, a piece that ends there on a hook within the
    /// tolerance loses it, and each line becomes one curve. Curves that run straight through
    /// the point stay as they are, and so does one that turns there with no other to run on
    /// along.
    #[test]
    fn a_curve_turning_onto_the_other_branch_is_cut_where_the_surfaces_touch() {
        let k = Kernel::default();
        let p = Point3::new;
        let square = |z: [f64; 4]| {
            Surface::from(
                BSplineSurface::create_bilinear_surface(
                    p(-1.0, -1.0, z[0]),
                    p(1.0, -1.0, z[1]),
                    p(-1.0, 1.0, z[2]),
                    p(1.0, 1.0, z[3]),
                )
                .unwrap(),
            )
        };
        let (saddle, plane) = (square([1.0, -1.0, -1.0, 1.0]), square([0.0; 4]));
        let domain = Extent2d::from_points(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0));
        let supports = [(&saddle, &domain), (&plane, &domain)];
        let intersection = |curves: &[&[(f64, f64)]]| {
            let mut ssi = SurfaceIntersection::default();
            for points in curves {
                let xyz: Vec<_> = points.iter().map(|&(x, y)| p(x, y, 0.0)).collect();
                let uv: Vec<_> = points
                    .iter()
                    .map(|&(x, y)| p(0.5 * (x + 1.0), 0.5 * (y + 1.0), 0.0))
                    .collect();
                ssi.curves_3d.push(polyline(3, &xyz));
                ssi.surface1_uv_curves.push(Some(polyline(2, &uv)));
                ssi.surface2_uv_curves.push(Some(polyline(2, &uv)));
                ssi.curve_types.push(TsectCurveType::default());
                ssi.deviations.push(0.0);
            }
            ssi
        };
        let tol = 1e-6;
        let tangency = 0.5_f64.to_radians();
        let ends = |ssi: &SurfaceIntersection| -> Vec<[Point3; 2]> {
            ssi.curves_3d
                .iter()
                .map(|c| {
                    let ivl = c.natural_interval();
                    [ivl.min(), ivl.max()].map(|t| c.evaluate_point(&k, t).unwrap())
                })
                .collect()
        };

        let found = intersection(&[
            &[(-1.0, 0.0), (0.0, 0.0), (0.0, 1.0)],
            &[(1.0, 0.0), (0.0, 0.0)],
            &[(0.0, -1.0), (0.0, -2e-6), (1e-6, -1e-6), (0.0, 0.0)],
        ]);
        let through = |ssi: &SurfaceIntersection| {
            run_through_contacts(&k, ssi, supports, &[Point3::ZERO], tol, tangency).unwrap()
        };
        let turned = through(&found).unwrap();
        let mut lines = ends(&turned);
        assert_eq!(lines.len(), 2, "{lines:?}");
        lines.sort_by(|a, b| a[0].y.abs().total_cmp(&b[0].y.abs()));
        for (line, along) in lines
            .iter()
            .zip([Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)])
        {
            let [a, b] = *line;
            assert!((a + b).length() < tol, "{line:?}");
            assert!(((b - a).dot(along).abs() - 2.0).abs() < tol, "{line:?}");
        }
        for (i, c) in turned.curves_3d.iter().enumerate() {
            assert!(turned.deviations[i] <= tol, "{:?}", turned.deviations);
            // one parameter: the three curves correspond at each of its values
            let ivl = c.natural_interval();
            for uvs in [&turned.surface1_uv_curves, &turned.surface2_uv_curves] {
                let uv = uvs[i].as_ref().unwrap().natural_interval();
                assert_eq!([uv.min(), uv.max()], [ivl.min(), ivl.max()]);
            }
            for (surface, uvs) in [
                (&saddle, &turned.surface1_uv_curves),
                (&plane, &turned.surface2_uv_curves),
            ] {
                let lift = certified_lift(&k, surface, uvs[i].as_ref().unwrap(), c, ivl, tol);
                assert!(lift.is_ok(), "{lift:?}");
            }
        }

        let straight = intersection(&[
            &[(-1.0, 0.0), (0.0, 0.0), (1.0, 0.0)],
            &[(0.0, -1.0), (0.0, 1.0)],
        ]);
        assert!(through(&straight).is_none());
        // a turn whose halves run on along no other curve is kept whole
        let alone = intersection(&[&[(-1.0, 0.0), (0.0, 0.0), (0.0, 1.0)]]);
        assert!(through(&alone).is_none());
    }

    /// Two directions out of a curve run on along one another where they are opposite, whatever
    /// their lengths. One too short to have a direction runs on along none: 45 degrees off, the
    /// cross product of two such underflows to zero.
    #[test]
    fn a_direction_runs_on_only_along_its_opposite() {
        let sine = det::sin(0.5_f64.to_radians());
        for scale in [1e-10, 1.0, 1e10] {
            let v = |x: f64, y: f64| Vec3::new(x * scale, y * scale, 0.0);
            assert!(runs_on(v(-1.0, 0.0), v(1.0, 0.0), sine), "{scale:e}");
            assert!(runs_on(v(-1.0, 0.0), v(1.0, 0.008), sine), "{scale:e}");
            assert!(!runs_on(v(-1.0, 0.0), v(1.0, 0.01), sine), "{scale:e}");
            assert!(!runs_on(v(-1.0, 0.0), v(1.0, 1.0), sine), "{scale:e}");
            assert!(!runs_on(v(1.0, 0.0), v(1.0, 0.0), sine), "{scale:e}");
        }
        let short = |x: f64, y: f64| Vec3::new(x * 1e-100, y * 1e-100, 0.0);
        assert!(!runs_on(short(-1.0, 0.0), short(1.0, 1.0), sine));
    }
}
