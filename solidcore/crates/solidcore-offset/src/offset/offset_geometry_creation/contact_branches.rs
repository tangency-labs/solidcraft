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
//! So each curve through `Q` is read clear of it: from a station on it one span, a parabola
//! with the station's point and tangent, runs to `Q`, the longest of a halving run that is
//! proved within the edge's tolerance of both surfaces over its length, and its image in each
//! surface's parameters within it of the span at every parameter. A curve whose two
//! halves do not run straight on is cut at `Q`, one that ends there with another tangent than
//! its span's is given the span, and the pieces are joined again by these tangents.

use super::{
    b_spline_part, contains, curve_of, dangling, det, distance, drop_index,
    join_through_tangent_points, max2, piece_ends, BSplineCurve, ClassObject, Curve, CurveKind,
    Extent1d, Extent2d, GlobalPointSolveOptions, Kernel, NoObject, OffsetBrep, OffsetExecutive,
    OffsetGeometryCreation, PieceEnd, Point3, Result, SolutionArray, SolutionObject,
    SolutionRequested, SolverOperation, Surface, SurfaceIntersection, Vec3, OP_MATE, PI,
};
use crate::nurbs::b_spline_curve::{BSplineCurveForm, CanonicalData, KnotType};
use crate::query::continuity::continuity_on;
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

    /// Those of `contacts`, points where the offsets of `edge`'s two faces touch, whose point on
    /// the faces themselves the edge runs through: a point of the edge away from both its ends,
    /// the nearest to the contact and the offset's distance from it. A contact beyond an end of
    /// the edge is another edge's: its nearest point of this one is that end, or farther off. In
    /// a local operation, whose faces move by their own distances, the distance is not compared.
    ///
    /// # Errors
    ///
    /// Those of the topology queries and of the point solves; [`SolidError::InvalidInput`] for an
    /// edge without a curve.
    pub(super) fn contacts_along<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        edge: O,
        contacts: &[Point3],
        tol: f64,
    ) -> Result<Vec<Point3>> {
        let mut through = Vec::new();
        if contacts.is_empty() {
            return Ok(through);
        }
        let handle = brep
            .edge_curve(edge)?
            .ok_or(dangling("edge without curve"))?;
        let curve = curve_of(brep, handle)?;
        let interval = brep.edge_interval(edge)?;
        let ends = [
            curve.evaluate_point(k, interval.min())?,
            curve.evaluate_point(k, interval.max())?,
        ];
        let moved = (!executive.is_local_operation()).then(|| self.offset_distance().abs());
        for &contact in contacts {
            let feet: SolutionArray<O> = curve.global_point_solve(
                k,
                &interval,
                SolverOperation::Minimize,
                contact,
                tol,
                SolutionRequested::Single,
                &GlobalPointSolveOptions::default(),
            )?;
            let Some(foot) = feet.get(0) else {
                continue;
            };
            let foot = curve.evaluate_point(k, foot.start.param(0)?)?;
            let apart = distance(foot, contact);
            if ends.iter().all(|&end| distance(foot, end) > tol)
                && moved.is_none_or(|moved| (apart - moved).abs() <= tol)
            {
                through.push(contact);
            }
        }
        Ok(through)
    }
}

/// Whether the two faces of an edge of `b` touch at one of its ends, their normals there within
/// the offsets' angle of tangency of each other, though they turn from each other along it.
///
/// # Errors
///
/// Those of the topology's queries and the evaluations.
pub fn faces_touch_at_edge_end(k: &Kernel, b: &crate::topology::Brep) -> Result<bool> {
    let tangent = OffsetGeometryCreation::default_tangency_tol_radians();
    for e in crate::topology::brep::p1::edges(b, None)? {
        let faces = crate::topology::edge::faces(b, e, None)?;
        let &[first, second] = faces.as_slice() else {
            continue;
        };
        let (Some(first_use), Some(second_use)) = (b.face(first)?.faceuse, b.face(second)?.faceuse)
        else {
            continue;
        };
        let Some(curve) = crate::topology::edge::curve(b, e)? else {
            continue;
        };
        if first == second {
            continue;
        }
        let used = crate::topology::edge::interval(b, e)?;
        let sides = [(b, first_use), (b, second_use)];
        let turned = |share: f64| -> Result<Option<f64>> {
            let at = continuity_on(k, curve, used.evaluate(share), sides, [None, None])?;
            Ok(at.map(|at| at.normal_angle))
        };
        let touch = |angle: Option<f64>| angle.is_some_and(|angle| angle <= tangent);
        if !touch(turned(0.0)?) && !touch(turned(1.0)?) {
            continue;
        }
        // (the stations between the ends that tell a tangent edge from one that turns)
        for share in [0.12, 0.34, 0.55, 0.78, 0.93] {
            if turned(share)?.is_some_and(|angle| angle > tangent) {
                return Ok(true);
            }
        }
    }
    Ok(false)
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
    let mut joined = ssi.clone();
    join_through_tangent_points(k, &mut joined, [s1, s2], tol, tangency_tol_radians)?;
    if ends_at(k, &joined, contacts, tol)? <= ends_at(k, found, contacts, tol)? {
        return Ok(Some(joined));
    }
    // (tangency-labs/solidcraft#41241) the trace can come to a point more than once along one
    // branch; an end with two others that continue it is joined to neither
    let mut once = found.clone();
    drop_repeats(k, &mut once, contacts, tol, sine)?;
    drop_repeats(k, &mut ssi, contacts, tol, sine)?;
    join_through_tangent_points(k, &mut ssi, [s1, s2], tol, tangency_tol_radians)?;
    let left_over = ends_at(k, &ssi, contacts, tol)? > ends_at(k, &once, contacts, tol)?;
    Ok((!left_over).then_some(ssi))
}

/// Drops from `ssi` each curve that ends at one of the `contacts` and repeats another
/// ([`repeats`]). The one kept is the one with the smaller deviation, the first of two alike.
///
/// # Errors
///
/// Those of the evaluations and the drops.
fn drop_repeats(
    k: &Kernel,
    ssi: &mut SurfaceIntersection,
    contacts: &[Point3],
    tol: f64,
    sine: f64,
) -> Result<()> {
    let mut ends = Vec::new();
    for piece in 0..ssi.curves_3d.len() {
        ends.push(piece_ends(k, ssi, piece)?);
    }
    let deviation = |i: usize| ssi.deviations.get(i).copied().unwrap_or(0.0);
    let mut dropped: Vec<usize> = Vec::new();
    for (j, (a, a_ends)) in ssi.curves_3d.iter().zip(&ends).enumerate() {
        for (i, (b, b_ends)) in ssi.curves_3d.iter().zip(&ends).enumerate().take(j) {
            let (Some(a_ends), Some(b_ends)) = (a_ends, b_ends) else {
                continue;
            };
            if dropped.contains(&i) || dropped.contains(&j) {
                continue;
            }
            if repeats(k, [a, b], [a_ends, b_ends], contacts, tol, sine)? {
                dropped.push(if deviation(j) < deviation(i) { i } else { j });
            }
        }
    }
    dropped.sort_unstable();
    for &at in dropped.iter().rev() {
        drop_index(&mut ssi.surface1_uv_curves, at);
        drop_index(&mut ssi.surface2_uv_curves, at);
        drop_index(&mut ssi.curves_3d, at);
        drop_index(&mut ssi.curve_types, at);
        drop_index(&mut ssi.deviations, at);
    }
    Ok(())
}

/// Whether the intersection curves `a` and `b` are one branch between the same two points, at
/// least one of them a contact: their ends agree within `tol`, either way round, at a contact
/// they leave in one direction (within `sine`), and each one's middle is on the other within
/// twice `tol`, as two curves each within `tol` of one branch are. The two branches that cross at
/// a contact leave it in four directions. Between the contact and their middles the curves are not
/// compared: the surfaces part so slowly there that two curves, each within the tolerance of both,
/// can lie farther than that from each other.
///
/// # Errors
///
/// Those of the evaluations and the drops.
fn repeats(
    k: &Kernel,
    curves: [&Curve; 2],
    [a, b]: [&[PieceEnd; 2]; 2],
    contacts: &[Point3],
    tol: f64,
    sine: f64,
) -> Result<bool> {
    let same = |a: &PieceEnd, b: &PieceEnd| distance(a.point, b.point) <= tol;
    let [b0, b1] = b;
    let paired = [[b0, b1], [b1, b0]]
        .into_iter()
        .find(|b| a.iter().zip(b).all(|(a, b)| same(a, b)));
    let Some(b) = paired else {
        return Ok(false);
    };
    let mut met = false;
    for (a, b) in a.iter().zip(b) {
        if contacts.iter().any(|&q| distance(a.point, q) <= tol) {
            if !runs_on(a.outward, -b.outward, sine) {
                return Ok(false);
            }
            met = true;
        }
    }
    if !met {
        return Ok(false);
    }
    let [a, b] = curves;
    for (one, other) in [(a, b), (b, a)] {
        k.check_cancelled(OP_MATE)?;
        let middle = one.evaluate_point(k, one.natural_interval().mid())?;
        let on = other.drop_point(
            k,
            &other.natural_interval(),
            middle,
            None,
            tol,
            None,
            SolverOperation::Minimize,
        )?;
        if !(on.success && on.distance <= 2.0 * tol) {
            return Ok(false);
        }
    }
    Ok(true)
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
    use crate::math::Point2;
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

        // the other line turns there too, and one half of it was traced again
        let repeated = intersection(&[
            &[(-1.0, 0.0), (0.0, 0.0), (0.0, 1.0)],
            &[(1.0, 0.0), (0.0, 0.0), (0.0, -1.0)],
            &[(0.0, -1.0), (0.0, 0.0)],
        ]);
        let once = through(&repeated).unwrap();
        let mut lines = ends(&once);
        assert_eq!(lines.len(), 2, "{lines:?}");
        lines.sort_by(|a, b| a[0].y.abs().total_cmp(&b[0].y.abs()));
        for [a, b] in lines {
            assert!((a + b).length() < tol, "{a:?} to {b:?}");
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
