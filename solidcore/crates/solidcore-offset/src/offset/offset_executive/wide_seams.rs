//! (not upstream, #34749) Seams the stitch welded wider than the body allows.
//!
//! Where two offset faces meet nearly tangentially, each kept its own trimmed boundary
//! curve, and the two curves end up a gap `g` apart (0.011–0.016 mm on #20595's file
//! shelled 3.5 mm). The stitch welds them into one edge whose tolerance its search radius
//! sets, `max(g + tol, 2 g)`, past the body's limit (`LARGE_SMALL_SIZE_RATIO` times its
//! tolerance, SMLib tests #59 and #82), so the shell was refused.
//!
//! The faces themselves are far closer than their curves: at a distance `s` across their
//! true meeting line, two surfaces at an angle `θ` are only `s θ` apart, so a curve between
//! the two lies within about `g² / 4d` of both (`d` the wall). Jackson (1995, §3.1) holds a
//! tolerant edge to a tube centred on one curve; the tube needs only cover the curve's
//! distance to each face. Each face's surface ends at its own curve, so the curve between
//! them lies just past both: the two surfaces are extended past their edges first, keeping
//! their parameters (as the offset extends a face, [`super::p1::extension_of`]), and the
//! faces take those extensions, so their other trims stay as they are. Measured on the
//! surfaces as they were, the curve's distance came to about half the gap, and its trims were
//! clamped at the domain's edge (a near-cusp on #20595's file at 3 mm). So for each such edge
//! [`mate_wide_seams`] puts one curve through the points midway between the edge's
//! projections on its two extended faces, rebuilds both trims on it, and lowers the edge's
//! tolerance to the certified distance from the curve to each extended face. The vertices at its ends move to the middle of the curve ends that meet there, and
//! take the gap measured to them. Nothing is kept unless every tolerance it set is under the
//! limit; otherwise the edge is left as the stitch made it. Edges under the limit are never
//! touched, so a body without such a seam is unchanged.

use std::collections::{BTreeMap, BTreeSet};

use super::p2::OffsetNotifications;
use super::step_gaps::moved_ball_is_clear;
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::context::Context;
use crate::geom::tol::LARGE_SMALL_SIZE_RATIO;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::crv_fit::p1::ParamMethod;
use crate::query::api_queries::surface_closest_point;
use crate::query::curve_surface_gap::{
    curve_surface_gap_bound_within, trim_same_parameter_gap_bound_within,
};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as bp1;
use crate::topology::edge;
use crate::topology::edgeuse::{p1 as eu, p3 as eu3};
use crate::topology::{vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

/// Points the mid curve passes through: enough for a cubic to follow a seam of a lofted
/// face (the certified bound below decides whether it did).
const SAMPLES: usize = 33;

/// How far a seam's faces are extended, in multiples of the seam's tolerance: the mid curve lies
/// half the gap, about half the tolerance, past each face's edge, so this is four times that.
const REACH: f64 = 2.0;

/// Rounds of projecting the midpoint onto both faces: each halves the midpoint's distance
/// from the faces' meeting line again.
const MID_ROUNDS: usize = 3;

/// Relative headroom on a certified bound before it is kept as a tolerance.
const HEADROOM: f64 = 1.0 + 1.0e-6;

/// A vertex's tolerance over its largest gap: an edge end it bounds lies within half the
/// tolerance, so twice the gap, with the margin `geom::tol` gives the same rule.
const VERTEX_COVER: f64 = 2.001;

/// Lowers every edge of `b` whose tolerance is at or past the body's limit, where one curve
/// between its two faces brings it, and its vertices, under the limit (module doc).
///
/// # Errors
///
/// Those of the projections, the fit, the trim rebuilds and the topology queries; a failed
/// attempt on one edge is rolled back and leaves the edge as it was.
pub(super) fn mate_wide_seams(
    kernel: &mut Kernel,
    b: &mut Brep,
    exact_offset: bool,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<()> {
    let limit = LARGE_SMALL_SIZE_RATIO * b.tolerance();
    if !(limit.is_finite() && limit > 0.0) {
        return Ok(());
    }
    let mut wide = Vec::new();
    for e in bp1::edges(b, None)? {
        let tolerance = b.edge(e)?.tolerance;
        if tolerance >= limit {
            wide.push((e, tolerance));
        }
    }
    // Each face's installed reach: a face two seams share is extended once, by the larger reach
    // either needs (#34749 review).
    let mut extended: BTreeMap<FaceId, f64> = BTreeMap::new();
    // Every seam's curve first: the vertices at their ends often join two or three such
    // edges, and a vertex can only come under the limit once all of them have.
    let mut ends = BTreeSet::new();
    for (e, tolerance) in wide {
        // how far this seam's faces are extended: past the mid curve, which lies half the gap
        // (half the stitch's tolerance) beyond each face's edge, four times over; from this
        // seam's own tolerance, so a wider edge elsewhere never asks more of these faces
        // (#34749 review)
        let margin = REACH * tolerance;
        kernel.check_cancelled("offset::offset_executive::wide_seams")?;
        // (told before the copies of the body and of the stores: #39522 review)
        if matches!(seam_to_mate(b, e, margin, &extended), Ok(None)) {
            continue;
        }
        // the rollback restores the B-rep only: the notification stores are kept beside it and
        // put back with it, and the attempt's observer calls wait for its outcome, so a seam
        // left as it was leaves no record of the edit and reaches no observer (#34749 review)
        let stores = (
            notifications.records.clone(),
            notifications.attributes.clone(),
        );
        let mated = Context::with_notifications_kept_if(
            kernel,
            |kernel| {
                let mated = b.with_rollback(
                    |b| {
                        mate_seam(
                            kernel,
                            b,
                            e,
                            (limit, margin),
                            &extended,
                            exact_offset,
                            notifications,
                        )
                    },
                    |kept| matches!(kept, Ok(Some(_))),
                );
                // (before an observer is called, which may panic: #40645 review)
                if !matches!(mated, Ok(Some(_))) {
                    (*notifications.records, *notifications.attributes) = stores;
                }
                mated
            },
            |kept| matches!(kept, Ok(Some(_))),
        );
        // a seam this pass cannot mate keeps the stitch's result, which is what `main` gives: a
        // refusal of the geometry leaves the seam as it was, so the optional repair never fails
        // the offset; a stop, a kernel defect and an unported call are passed on (#34749 review)
        let mated = match mated {
            Ok(m) => m,
            Err(e) if e.is_cancelled() || e.is_defect() || e.is_unported() => return Err(e),
            Err(_) => None,
        };
        if let Some(faces) = mated {
            for (f, reach) in faces {
                let installed = extended.entry(f).or_insert(0.0);
                *installed = installed.max(reach);
            }
            // the ends through the edge's uses: the stitch rewires only those, so the edge's
            // cached pair can name a vertex it merged away (#34749 review)
            let (start, end) = edge::start_end_vertices(b, e)?;
            ends.extend(start);
            ends.extend(end);
        }
    }
    for v in ends {
        kernel.check_cancelled("offset::offset_executive::wide_seams")?;
        // as for a seam: a vertex left where it was leaves no record of the move, on any path,
        // an error of the gap measure included (#34749 review)
        let stores = (
            notifications.records.clone(),
            notifications.attributes.clone(),
        );
        let moved = Context::with_notifications_kept_if(
            kernel,
            |kernel| {
                let moved = b.with_rollback(
                    |b| recentre_vertex(kernel, b, v, limit, notifications),
                    |kept| matches!(kept, Ok(true)),
                );
                if !matches!(moved, Ok(true)) {
                    (*notifications.records, *notifications.attributes) = stores;
                }
                moved
            },
            |kept| matches!(kept, Ok(true)),
        );
        if let Err(e) = moved {
            if e.is_cancelled() || e.is_defect() || e.is_unported() {
                return Err(e);
            }
        }
    }
    // a stop that a surface's extension read as one side it could not extend left its seam as it
    // was: it is passed on here, also after the last one (#34749 review)
    kernel.check_cancelled("offset::offset_executive::wide_seams")
}

/// [`mate_wide_seams`] on one edge: its two faces, now holding their extensions, each with how
/// far its extension reaches past it, when the edge's new tolerance is under `limit` (the caller
/// keeps the edit and then recentres the vertices at its ends), `None` when the edge is not a
/// seam of two faces or the mid curve does not bring it under (the caller rolls back). A face in
/// `extended` holds its extension by the reach given there, kept when it is at least `margin`;
/// any other is extended here, by `margin`, or by the shorter distance its extension names where
/// a side cannot be measured that far.
fn mate_seam(
    k: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    (limit, margin): (f64, f64),
    extended: &BTreeMap<FaceId, f64>,
    exact_offset: bool,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<Option<[(FaceId, f64); 2]>> {
    let Some(((f0, f1), (s0, s1))) = seam_to_mate(b, e, margin, extended)? else {
        return Ok(None);
    };
    // each face's extended surface, with how far it reaches past the face
    let extend = |f: FaceId, s: Surface| -> Result<(Surface, f64)> {
        if let Some(&reach) = extended.get(&f).filter(|&&reach| reach >= margin) {
            return Ok((s, reach));
        }
        // the boundary span's polynomial continued, smooth in the parameters
        let grown = |distance: f64| {
            s.extended_sides_keeping_parameters(
                k,
                &crate::surface::side::BoxSide::ALL,
                crate::surface::extend::Continuity::Natural,
                distance,
            )
            .map(|m| m.surface)
        };
        match grown(margin) {
            Ok(surface) => Ok((surface, margin)),
            // (#34749, the #20595 loft at 5 mm) a side whose length across cannot be measured at
            // the full reach names the longest distance found that can be: that one serves while
            // it still reaches past the mid curve, half the gap (about half the seam's tolerance)
            // beyond the face's edge, which the certified gap bound below then proves; the mitre
            // sheets take a refusal's distance the same way
            Err(SolidError::ExtendRefused {
                refusal: crate::surface::extend::ExtendRefusal::NotExact,
                distance: Some(room),
                ..
            }) if room.is_finite() && room > margin / (2.0 * REACH) && room < margin => {
                Ok((grown(room)?, room))
            }
            Err(e) => Err(e),
        }
    };
    let ((g0, reach0), (g1, reach1)) = (extend(f0, s0)?, extend(f1, s1)?);
    let surfaces = (g0, g1);
    let (curve, interval) = {
        let data = b.edge(e)?;
        (data.curve.clone(), data.interval)
    };
    let Some(curve) = curve else {
        return Ok(None);
    };
    let (t0, t1) = (interval.min(), interval.max());
    if !(t0.is_finite() && t1.is_finite() && t0 < t1) {
        return Ok(None);
    }
    let mut params = Vec::new();
    let mut points = Vec::new();
    let last = SAMPLES - 1;
    for i in 0..SAMPLES {
        let t = if i == last {
            t1
        } else {
            t0 + (t1 - t0) * (i as f64 / last as f64)
        };
        let mut m = curve.evaluate_point(k, t)?;
        for _ in 0..MID_ROUNDS {
            let a = surface_closest_point(k, &surfaces.0, m)?.closest.point;
            let c = surface_closest_point(k, &surfaces.1, m)?.closest.point;
            m = midpoint(a, c);
        }
        params.push(t);
        points.push(m);
    }
    let mid = BSplineCurve::interpolate_points(
        &points,
        Some(&params),
        3,
        None,
        None,
        false,
        ParamMethod::ChordLength,
    )?;
    let floor = b.tolerance() * 1.0e-3;
    let mut width = b.tolerance();
    let range = mid.natural_interval();
    // Each face's extended surface, over its whole domain: the faces of an offset are offset
    // surfaces, which the face bound cannot enclose, while this one takes them through their
    // base's net when the offset is exact (`exact_offset`, as the gap bridges are bounded).
    for surface in [&surfaces.0, &surfaces.1] {
        // a fitted base's net is not its definition, and its gap to it is not in the bound: no
        // seam is sized through it (#34749 review)
        if exact_offset && super::step_gaps::fitted_base(surface) {
            return Ok(None);
        }
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let Some(bound) = curve_surface_gap_bound_within(
            k,
            surface,
            &domain,
            &mid,
            [range.min(), range.max()],
            floor,
            [floor, limit],
            exact_offset,
        )?
        else {
            return Ok(None);
        };
        if !(bound.is_finite() && bound * HEADROOM < limit) {
            return Ok(None);
        }
        width = width.max(bound * HEADROOM);
    }
    let held = [(f0, surfaces.0.clone()), (f1, surfaces.1.clone())];
    for (f, surface) in [(f0, surfaces.0), (f1, surfaces.1)] {
        if !extended.get(&f).is_some_and(|&reach| reach >= margin) {
            take_extension(k, b, f, surface, notifications)?;
        }
    }
    let space = Curve::from(mid);
    super::step_gaps::set_edge_curve(k, b, e, space.clone(), notifications)?;
    for u in b.edge(e)?.edgeuses.clone() {
        eu::delete_uv_trim_curve(b, u)?;
        eu3::get_or_create_uv_trim_curve(k, b, u, false, false, true)?.status?;
    }
    edge::set_tolerance(b, e, width, false, false)?;
    // (#34749) The trims above were fitted at the stitch's wide tolerance, so a fit can come
    // back as the face's old boundary while the new curve runs past it (0.012 mm off on the
    // #20595 loft at 5 mm, where the shrink to the trims then cut the seam off its faces). Each
    // trim's image is certified against the new curve at the lowered tolerance; one that misses
    // is fitted again at it, and where that one is not certified either (or the fit raises the
    // tolerance to the limit), the seam is left as it was (#34749 review: a tolerance its trims
    // do not meet is never stored).
    let span = [range.min(), range.max()];
    for u in b.edge(e)?.edgeuses.clone() {
        let Some(surface) = eu::face(b, u)?
            .and_then(|f| held.iter().find(|h| h.0 == f))
            .map(|h| &h.1)
        else {
            return Ok(None);
        };
        if trim_fits(k, b, u, surface, &space, span, width)? {
            continue;
        }
        eu::delete_uv_trim_curve(b, u)?;
        // a fit the geometry refuses leaves the seam as it was; a stop and a kernel defect are
        // passed on, as from the first fit above (#34749 review)
        if let Err(e) = eu3::get_or_create_uv_trim_curve(k, b, u, false, false, true)?.status {
            if e.is_cancelled() || e.is_defect() || e.is_unported() {
                return Err(e);
            }
            return Ok(None);
        }
        let now = edge::tolerance(b, e)?;
        if !(now < limit && trim_fits(k, b, u, surface, &space, span, now)?) {
            return Ok(None);
        }
    }
    Ok(Some([(f0, reach0), (f1, reach1)]))
}

/// Whether edge use `u`'s UV trim on `surface` has its image within `tol` of `space` over
/// `span` (the curve's parameters), by a certified bound
/// ([`crate::query::curve_surface_gap::trim_image_gap_bound_within`]); `false` where the trim is
/// missing or the bound is not enclosed.
///
/// The trims are fitted to the edge's own parameter, so the gap at equal parameters is asked for
/// first. It is never less than the gap of the two as sets, so where it is within `tol` the trim
/// fits, without the map between the parameters that the general bound works out. That map was
/// nearly all the time of this step: a small box whose twelve edges are wide took 1.1 s in place
/// of 18 ms. A trim whose parameter runs otherwise still takes the general bound.
///
/// # Errors
///
/// Those of the bound.
fn trim_fits(
    k: &Kernel,
    b: &Brep,
    u: EdgeuseId,
    surface: &Surface,
    space: &Curve,
    span: [f64; 2],
    tol: f64,
) -> Result<bool> {
    let (Some(uv), _) = eu::uv_trim_curve(b, u)? else {
        return Ok(false);
    };
    let uv = uv.clone();
    let same_parameter = trim_same_parameter_gap_bound_within(
        k,
        surface,
        space,
        &uv,
        span,
        0.0,
        [tol, tol],
        Some(1),
    )?;
    if same_parameter.is_some_and(|g| g <= tol) {
        return Ok(true);
    }
    Ok(
        crate::query::curve_surface_gap::trim_image_gap_bound_within(
            k,
            surface,
            space,
            &uv,
            span,
            0.0,
            [tol, tol],
            Some(1024),
        )?
        .is_some_and(|g| g <= tol),
    )
}

/// Gives face `f` the extension `surface` of its surface, which keeps its parameters, so each
/// of its edge uses keeps the UV trim it holds (taken off across the change of surface and
/// given back, as a procedural blend's net replaces its surface). The change is published
/// through `notifications` and the kernel's context, inside the caller's conditional scope, so
/// observers hear of a kept extension only (#34749 review).
///
/// # Errors
///
/// Those of the topology reads and of the surface change.
fn take_extension(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    surface: Surface,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<()> {
    let mut held = Vec::new();
    for u in crate::topology::face::p4::upward_edgeuses(b, f, false, None)? {
        let mate = eu::mate(b, u)?;
        for x in [Some(u), mate].into_iter().flatten() {
            let r = b.edgeuse_mut(x)?;
            if let Some(c) = r.uv_trim_curve.take() {
                held.push((x, c, r.drop_curve_fail.take()));
            }
        }
    }
    let key_of = notifications.result_key_of;
    let this = key_of(EntityRef::Face(f));
    let mut stores = edge::NotificationStores {
        records: &mut *notifications.records,
        attributes: &mut *notifications.attributes,
        key_of,
    };
    let mut state = edge::NotifyState::from_kernel_stores(&mut stores);
    state.with_kernel_env(k, |k, env| {
        crate::topology::face::p1::set_surface_notified(
            k,
            b,
            env,
            f,
            this,
            surface,
            true,
            [None, None],
        )
    })?;
    for (x, c, fail) in held {
        let r = b.edgeuse_mut(x)?;
        r.uv_trim_curve = Some(c);
        r.drop_curve_fail = fail;
    }
    // the trims ran along the old surface's sides at most: whether they are the rectangle of
    // the larger one is found when next asked
    b.face_mut(f)?.rectangular_trim = crate::topology::face::p2::UNSURE;
    Ok(())
}

/// The two faces of the seam `e` where [`mate_seam`] may bring them together, `None` where it would
/// leave them. No extension keeps the definition a net carries (the net would stand in for it on the
/// whole face), so a seam whose face would have to extend one by `margin`, itself or as an offset's
/// base, is left as it is (#34749 review).
fn seam_to_mate(
    b: &Brep,
    e: EdgeId,
    margin: f64,
    extended: &BTreeMap<FaceId, f64>,
) -> Result<Option<SeamFaces>> {
    let Some(seam) = seam_faces(b, e)? else {
        return Ok(None);
    };
    let ((f0, f1), (s0, s1)) = &seam;
    let kept = [(f0, s0), (f1, s1)]
        .into_iter()
        .all(|(f, s)| extended.get(f).is_some_and(|&reach| reach >= margin) || !is_defined(s));
    Ok(kept.then_some(seam))
}

/// A seam's two faces and their surfaces.
type SeamFaces = ((FaceId, FaceId), (Surface, Surface));

/// The two faces of a seam edge and their surfaces: `None` unless the edge bounds exactly two
/// different faces that both hold a surface. Counted by faces, not by edge uses: each face of a
/// solid has two face uses, so an edge between two faces has four uses (#34749).
fn seam_faces(b: &Brep, e: EdgeId) -> Result<Option<SeamFaces>> {
    let faces = edge::faces(b, e, None)?;
    let &[f0, f1] = faces.as_slice() else {
        return Ok(None);
    };
    if f0 == f1 {
        return Ok(None);
    }
    let (Some(s0), Some(s1)) = (b.face(f0)?.surface.clone(), b.face(f1)?.surface.clone()) else {
        return Ok(None);
    };
    Ok(Some(((f0, f1), (s0, s1))))
}

fn midpoint(a: Point3, c: Point3) -> Point3 {
    a + (c - a) * 0.5
}

/// Moves `v` to the middle of the box of its edges' ends there, and sets its tolerance to
/// the largest gap measured from it (never under its edges' tolerances): `true` when that
/// is under `limit`.
fn recentre_vertex(
    k: &mut Kernel,
    b: &mut Brep,
    v: VertexId,
    limit: f64,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<bool> {
    let mut lo: Option<Point3> = None;
    let mut hi: Option<Point3> = None;
    let mut edge_tol = b.tolerance();
    for e in vertex::edges(b, v, None)? {
        let (curve, interval, tolerance) = {
            let data = b.edge(e)?;
            (data.curve.clone(), data.interval, data.tolerance)
        };
        edge_tol = edge_tol.max(tolerance);
        let Some(curve) = curve else {
            continue;
        };
        let p0 = curve.evaluate_point(k, interval.min())?;
        let p1 = curve.evaluate_point(k, interval.max())?;
        // the end the edge uses at `v`, read through its uses (the curve's start is the start
        // vertex): on a short edge the far end can lie nearer `v`'s old place (#34749 review)
        let (a, z) = edge::start_end_vertices(b, e)?;
        let ends: Vec<Point3> = match (a == Some(v), z == Some(v)) {
            (true, true) => vec![p0, p1],
            (true, false) => vec![p0],
            (false, true) => vec![p1],
            (false, false) => continue,
        };
        for p in ends {
            lo = Some(lo.map_or(p, |l| componentwise(l, p, f64::min)));
            hi = Some(hi.map_or(p, |h| componentwise(h, p, f64::max)));
        }
    }
    let (Some(lo), Some(hi)) = (lo, hi) else {
        return Ok(false);
    };
    let centre = midpoint(lo, hi);
    let was = b.vertex(v)?.point;
    // published with the kernel's context, inside the caller's conditional scope, so the
    // observers hear of a kept move only (#34749 review)
    let key_of = notifications.result_key_of;
    vertex::set_point(
        b,
        v,
        centre,
        &mut *notifications.records,
        &mut *notifications.attributes,
        Some(&mut k.context),
        key_of(EntityRef::Vertex(v)),
        &|vu| key_of(EntityRef::Vertexuse(vu)),
    )?;
    for vu in vertex::vertexuses(b, v)? {
        let u = b.vertexuse_mut(vu)?;
        u.vertex_edge_gap.reset();
        u.vertex_face_gap.reset();
    }
    // every gap is listed when no tolerance is given, so the list must be there
    let mut held = Vec::new();
    let gap = vertex::max_gap_3d(k, b, v, Some(&mut held), None)?.map_or(0.0, |g| g.gap.length());
    // an edge end must lie within half the vertex's tolerance (the kernel's coverage rule, as
    // `geom::tol` sizes a vertex from its gaps), so the gap is doubled with the same margin
    // (#34749 review)
    // each edge end at `v` is taken by an enclosure of the curve's true end, its evaluation
    // error counted, so the coverage holds for the true ends; an end with no such bound leaves
    // the vertex where it was (#34749 review)
    let mut reach = 0.0_f64;
    for x in vertex::edges(b, v, None)? {
        let (curve, interval) = {
            let data = b.edge(x)?;
            (data.curve.clone(), data.interval)
        };
        let Some(curve) = curve else {
            continue;
        };
        let (s0, s1) = edge::start_end_vertices(b, x)?;
        for (end, t) in [(s0, interval.min()), (s1, interval.max())] {
            if end != Some(v) {
                continue;
            }
            let Some(true_end) = super::p1::curve_point_enclosure(k, &curve, t)? else {
                return Ok(false);
            };
            reach = reach.max(super::p1::point_gap_upper(centre, true_end));
        }
    }
    let tolerance = (VERTEX_COVER * gap.max(reach)).max(edge_tol);
    if !(gap.is_finite() && tolerance < limit) {
        return Ok(false);
    }
    // a vertex or edge of the body it did not reach before must stay out of its new ball: the merge
    // would take the two for one. Only a ball inside the old one reaches nothing new: one that moved
    // can reach past it with a smaller tolerance too (#34749 review)
    let clear = |b: &Brep| moved_ball_is_clear(k, b, v, tolerance, was, |_| Ok(false));
    if was.distance(centre) + tolerance > b.vertex(v)?.tolerance && !clear(b)? {
        return Ok(false);
    }
    vertex::set_tolerance(b, v, tolerance, false, false)?;
    Ok(true)
}

/// Whether `s` is what a definition says rather than its own net: a blend, a swept wall or an
/// offset sheet, by its kind or by the definition its net carries
/// ([`Surface::procedural_definition`]), an evaluation copy of a net fitted to one
/// ([`Surface::net_is_fitted`]), or an offset of such a surface, however often offset. Extending the face would leave
/// the definition behind, so its seam is left as the stitch made it (#34749 review).
fn is_defined(s: &Surface) -> bool {
    let mut at = s;
    loop {
        if at.procedural_definition().is_some() || at.net_is_fitted() {
            return true;
        }
        let SurfaceKind::OffsetSurface(offset) = at.kind() else {
            return false;
        };
        at = offset.base_surface();
    }
}

fn componentwise(a: Vec3, c: Vec3, pick: fn(f64, f64) -> f64) -> Vec3 {
    Vec3::new(pick(a.x, c.x), pick(a.y, c.y), pick(a.z, c.z))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An edge between two faces of a solid is a seam with those two faces (#34749): the edge of a
    /// box from (0, 0, 10) to (10, 0, 10) bounds its top and its front. Each face's two face uses
    /// give the edge four uses; read by its uses, as at first, no edge of a solid was a seam, so
    /// no wide seam was ever mated.
    #[test]
    fn an_edge_between_two_faces_of_a_solid_is_a_seam() {
        use crate::primitive::api_primitives::create_box;

        let mut kernel = Kernel::default();
        let b = create_box(&mut kernel, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let at = |v: VertexId| b.vertex(v).unwrap().point;
        let near = |p: Point3, x: f64| p.distance(Point3::new(x, 0.0, 10.0)) < 1e-9;
        let e = bp1::edges(&b, None)
            .unwrap()
            .into_iter()
            .find(|&e| {
                let ends = [
                    edge::start_vertex(&b, e).unwrap(),
                    edge::end_vertex(&b, e).unwrap(),
                ];
                let [Some(s), Some(t)] = ends else {
                    return false;
                };
                (near(at(s), 0.0) && near(at(t), 10.0)) || (near(at(s), 10.0) && near(at(t), 0.0))
            })
            .unwrap();
        let mut faces = edge::faces(&b, e, None).unwrap();
        faces.sort_unstable();
        let ((f0, f1), _) = seam_faces(&b, e).unwrap().expect("a seam");
        let mut got = vec![f0, f1];
        got.sort_unstable();
        assert_eq!(faces.len(), 2);
        assert_eq!(
            b.edge(e).unwrap().edgeuses.len(),
            4,
            "two uses a face, as the doc says"
        );
        assert_eq!(got, faces);
    }

    /// (#34749 review) A face whose surface is what a definition says is one whatever the definition:
    /// a certified offset sheet (a net 2 mm above a flat patch that keeps the patch and the distance)
    /// is, and so is an offset of it; the bare patch and an offset of that are not.
    #[test]
    fn a_net_that_carries_an_offset_definition_is_defined() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as Net;
        use crate::surface::offset_definition::certified_sheet_surface;
        use crate::surface::offset_surface::OffsetSurface;

        let kernel = Kernel::default();
        let flat = |z: f64| {
            let row = |x: f64| [0.0, 10.0].map(|y| CPoint::new(x, y, z, 1.0)).to_vec();
            let knots = || vec![0.0, 0.0, 10.0, 10.0];
            Net::new(vec![row(0.0), row(10.0)], 1, 1, knots(), knots()).unwrap()
        };
        let bare = Surface::from(BSplineSurface::from_nurb(flat(0.0), false));
        let sheet = certified_sheet_surface(flat(2.0), bare.clone(), 2.0, 0.0).unwrap();
        let moved = |s: &Surface| {
            Surface::from(OffsetSurface::new(&kernel, 1.0, s.clone(), true, 0).unwrap())
        };
        assert!(is_defined(&sheet) && is_defined(&moved(&sheet)));
        assert!(!is_defined(&bare) && !is_defined(&moved(&bare)));
    }

    /// A kept extension and a kept vertex move reach the observers (#34749 review): the pass's
    /// edits are published only when kept ([`Context::with_notifications_kept_if`]), so each
    /// setter must notify through the kernel's context. `take_extension` on a box's top face and
    /// `recentre_vertex` on one of its corners each deliver a `ChangeGeometry` call naming that
    /// face or vertex. Before, the surface was set with an empty environment and the vertex with
    /// no context, so the observer heard neither, while the same pass's new edge curves reached
    /// it.
    #[test]
    fn a_kept_extension_and_vertex_move_reach_the_observers() {
        use std::sync::{Arc, Mutex};

        use crate::geom::attribute::{AttributeStore, ObjectKey};
        use crate::geom::context::NotifyCallback;
        use crate::geom::object::{NotifyOperation, ObjectRef};
        use crate::primitive::api_primitives::create_box;
        use crate::topology::RegionId;

        type Log = Arc<Mutex<Vec<(NotifyOperation, ObjectRef)>>>;
        #[derive(Debug)]
        struct Heard(Log);
        impl NotifyCallback for Heard {
            fn execute(
                &mut self,
                operation: NotifyOperation,
                caller: ObjectRef,
                _: Option<ObjectRef>,
                _: Option<ObjectRef>,
                _: Option<ObjectRef>,
            ) -> Result<()> {
                if let Ok(mut l) = self.0.lock() {
                    l.push((operation, caller));
                }
                Ok(())
            }
        }

        let mut kernel = Kernel::default();
        let log: Log = Arc::default();
        kernel
            .context
            .set_user_notify_callback(Some(Box::new(Heard(log.clone()))));
        let mut b = create_box(&mut kernel, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        // each face and vertex its own identity, so a call names what it is about
        let named = |e: EntityRef| ObjectRef {
            key: ObjectKey(match e {
                EntityRef::Face(f) => 1_000 + u64::from(f.index()),
                EntityRef::Vertex(v) => 2_000 + u64::from(v.index()),
                _ => 1,
            }),
            type_code: 0,
        };
        let dummy = ObjectRef {
            key: ObjectKey(1),
            type_code: 0,
        };
        let curve_ref = |_: EdgeId, _: i64| dummy;
        let source_lists = |_: bool, _: RegionId| [dummy, dummy];
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let mut notifications = OffsetNotifications {
            records: &mut records,
            attributes: &mut attributes,
            original_key_of: &named,
            result_key_of: &named,
            original_curve_ref: &curve_ref,
            result_curve_ref: &curve_ref,
            boolean_source_lists: &source_lists,
            result_brep: dummy,
            merge_identities: None,
        };
        let heard = |about: ObjectRef| {
            log.lock()
                .unwrap()
                .iter()
                .any(|&(op, caller)| op == NotifyOperation::ChangeGeometry && caller == about)
        };

        let top = bp1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let s = b.face(f).unwrap().surface.clone().unwrap();
                let p = surface_closest_point(&kernel, &s, Point3::new(5.0, 5.0, 10.0)).unwrap();
                p.closest.point.distance(Point3::new(5.0, 5.0, 10.0)) < 1e-9
            })
            .expect("the top face");
        let surface = b.face(top).unwrap().surface.clone().unwrap();
        b.face_mut(top).unwrap().rectangular_trim = 1;
        take_extension(&mut kernel, &mut b, top, surface, &mut notifications).unwrap();
        assert_eq!(
            b.face(top).unwrap().rectangular_trim,
            crate::topology::face::p2::UNSURE,
            "a face is no longer known to fill the rectangle of its larger surface"
        );
        assert!(
            heard(named(EntityRef::Face(top))),
            "a kept extension reaches the observers: {:?}",
            log.lock().unwrap()
        );

        let corner = bp1::vertices(&b, None).unwrap()[0];
        let moved = recentre_vertex(&mut kernel, &mut b, corner, 1.0, &mut notifications).unwrap();
        assert!(moved, "a box corner is under the limit once centred");
        assert!(
            heard(named(EntityRef::Vertex(corner))),
            "a kept vertex move reaches the observers: {:?}",
            log.lock().unwrap()
        );
    }

    /// (#34749 review) A vertex put in the middle of its edges' ends takes a tolerance that covers
    /// them only where nothing else of the body comes to lie in it. An edge at the corner of a box
    /// has a tolerance of 0.5 mm, which the corner has to take. On a box 10 mm high it does; on one of
    /// 0.3 mm the corner above lies within it, and the vertex is left.
    ///
    /// The same where the vertex moves and its tolerance shrinks. The upright edge at the corner
    /// starts 0.6 mm above it, so the vertex moves 0.3 mm up and takes 0.6 mm in place of 0.8 mm: it
    /// now reaches 0.9 mm up, and a corner 0.85 mm up, which it did not reach before, comes to lie
    /// in it.
    #[test]
    fn a_recentred_vertex_does_not_grow_over_another() {
        use crate::geom::attribute::{AttributeStore, ObjectKey};
        use crate::geom::extent1d::Extent1d;
        use crate::geom::object::ObjectRef;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::RegionId;

        for (high, lifted, moves) in [
            (10.0, false, true),
            (0.3, false, false),
            (10.0, true, true),
            (0.85, true, false),
        ] {
            let mut k = Kernel::default();
            let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, high).unwrap();
            let far = |b: &Brep, v: VertexId| vertex::point(b, v).unwrap().length();
            let corner = b.vertex_list().iter().copied().find(|&v| far(&b, v) < 1e-9);
            let corner = corner.expect("the corner at the origin");
            let to = |b: &Brep, end: Point3| {
                let at_corner = vertex::edges(b, corner, None).unwrap();
                let ends_there = |&e: &EdgeId| {
                    let ends = edge::vertices(b, e, None).unwrap();
                    let mut points = ends.into_iter().flatten().map(|v| vertex::point(b, v));
                    points.any(|p| p.unwrap().distance(end) < 1e-9)
                };
                at_corner.into_iter().find(ends_there).expect("an edge")
            };
            if lifted {
                b.vertex_mut(corner).unwrap().tolerance = 0.8;
                let up = to(&b, Point3::new(0.0, 0.0, high));
                let ivl = b.edge(up).unwrap().interval;
                let cut = ivl.length() * 0.6 / high;
                let starts_here = edge::start_end_vertices(&b, up).unwrap().0 == Some(corner);
                let kept = if starts_here {
                    Extent1d::from_min_max(ivl.min() + cut, ivl.max())
                } else {
                    Extent1d::from_min_max(ivl.min(), ivl.max() - cut)
                };
                b.edge_mut(up).unwrap().interval = kept;
            } else {
                let along = to(&b, Point3::new(10.0, 0.0, 0.0));
                b.edge_mut(along).unwrap().tolerance = 0.5;
            }

            let any = ObjectRef {
                key: ObjectKey(1),
                type_code: 0,
            };
            let key_of = |_: EntityRef| any;
            let curve_ref = |_: EdgeId, _: i64| any;
            let source_lists = |_: bool, _: RegionId| [any, any];
            let mut records = crate::topology::topology::NotifyRecords::new();
            let mut attributes = AttributeStore::default();
            let mut notifications = OffsetNotifications {
                records: &mut records,
                attributes: &mut attributes,
                original_key_of: &key_of,
                result_key_of: &key_of,
                original_curve_ref: &curve_ref,
                result_curve_ref: &curve_ref,
                boolean_source_lists: &source_lists,
                result_brep: any,
                merge_identities: None,
            };
            let moved = recentre_vertex(&mut k, &mut b, corner, 1.0, &mut notifications);
            assert_eq!(moved.unwrap(), moves, "{high} {lifted}");
        }
    }

    /// (#34749) Every edge of a box is made wider than the body allows, as the stitch leaves the
    /// edges of some small boxes. The step brings each edge and corner back under the limit, with the
    /// corners where they were, and proves every new trim at equal parameters: no trim is bisected
    /// over a fitted map of the parameters, which cost 0.1 s an edge before.
    #[test]
    fn a_wide_box_is_mated_without_fitting_a_map_of_the_parameters() {
        use crate::geom::attribute::{AttributeStore, ObjectKey};
        use crate::geom::object::ObjectRef;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::RegionId;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 20.0, 30.0).unwrap();
        let limit = LARGE_SMALL_SIZE_RATIO * b.tolerance();
        let edges = bp1::edges(&b, None).unwrap();
        for &e in &edges {
            b.edge_mut(e).unwrap().tolerance = 1.5 * limit;
        }
        let any = ObjectRef {
            key: ObjectKey(1),
            type_code: 0,
        };
        let key_of = |_: EntityRef| any;
        let curve_ref = |_: EdgeId, _: i64| any;
        let source_lists = |_: bool, _: RegionId| [any, any];
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let mut notifications = OffsetNotifications {
            records: &mut records,
            attributes: &mut attributes,
            original_key_of: &key_of,
            result_key_of: &key_of,
            original_curve_ref: &curve_ref,
            result_curve_ref: &curve_ref,
            boolean_source_lists: &source_lists,
            result_brep: any,
            merge_identities: None,
        };
        mate_wide_seams(&mut k, &mut b, true, &mut notifications).unwrap();
        assert_eq!(edges.len(), 12);
        for &e in &edges {
            let tolerance = b.edge(e).unwrap().tolerance;
            assert!(tolerance < limit, "{e:?} is left at {tolerance:e}");
        }
        for v in bp1::vertices(&b, None).unwrap() {
            let (p, tolerance) = (
                vertex::point(&b, v).unwrap(),
                b.vertex(v).unwrap().tolerance,
            );
            let near = |x: f64, side: f64| x.abs().min((x - side).abs()) < 1.0e-9;
            assert!(
                near(p.x, 10.0) && near(p.y, 20.0) && near(p.z, 30.0),
                "{p:?}"
            );
            assert!(tolerance < limit, "{v:?} is left at {tolerance:e}");
        }
        assert_eq!(k.work_counters.fitted_trim_bisections(), 0);
    }

    /// (#34749) A trim is proved at equal parameters first, and by the general bound where that does
    /// not hold: a trim along the curve that runs at another pace fits by the general bound alone
    /// (at equal parameters it is up to 0.05 mm off), and one 0.1 mm beside the curve fits by neither.
    #[test]
    fn a_trim_at_another_pace_still_fits_by_the_general_bound() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::crv_basic::Curve as NetCurve;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as Net;
        use crate::primitive::api_primitives::create_box;

        let row = |x: f64| [0.0, 10.0].map(|y| CPoint::new(x, y, 0.0, 1.0)).to_vec();
        let knots = || vec![0.0, 0.0, 10.0, 10.0];
        let net = Net::new(vec![row(0.0), row(10.0)], 1, 1, knots(), knots()).unwrap();
        let flat = Surface::from(BSplineSurface::from_nurb(net, false));
        // from (1, 5) to (9, 5), through as many points as a seam's mid curve
        let params: Vec<f64> = (0..SAMPLES).map(|i| i as f64 / 32.0).collect();
        let points: Vec<Point3> = params
            .iter()
            .map(|t| Point3::new(1.0 + 8.0 * t, 5.0, 0.0))
            .collect();
        let way = ParamMethod::ChordLength;
        let space =
            BSplineCurve::interpolate_points(&points, Some(&params), 3, None, None, false, way);
        let space = Curve::from(space.unwrap());
        let trim = |middle: f64, y: f64| {
            let points = [1.0, middle, 9.0].map(|x| CPoint::new(x, y, 0.0, 1.0));
            let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
            let net = NetCurve::new(points.to_vec(), 2, knots).unwrap();
            Curve::from(BSplineCurve::from_nurb(net, 2, false))
        };
        for (uv, fits, by_the_general_bound) in [
            (trim(5.0, 5.0), true, false),
            (trim(4.9, 5.0), true, true),
            (trim(5.0, 5.1), false, true),
        ] {
            let mut k = Kernel::default();
            let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
            let e = bp1::edges(&b, None).unwrap()[0];
            let u = b.edge(e).unwrap().edgeuses[0];
            b.edgeuse_mut(u).unwrap().uv_trim_curve = Some(uv);
            let got = trim_fits(&k, &b, u, &flat, &space, [0.0, 1.0], 1.0e-6).unwrap();
            let general = k.work_counters.fitted_trim_bisections() > 0;
            assert_eq!((got, general), (fits, by_the_general_bound));
        }
    }
}
