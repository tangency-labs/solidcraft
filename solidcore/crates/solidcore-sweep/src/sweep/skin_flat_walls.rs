//! Not upstream: a skin's flat walls as planes (WR-782), always (upstream every wall is a B-spline).
//!
//! `SmApiCreateSkinPrimitive` makes every side wall a B-spline surface, also where the wall is
//! flat: a loft whose sections' corners line up (through three or more sections, or with lines
//! beside arcs) gets planar trapezoids as bilinear, quadratic or cubic B-splines. Such a face is
//! free-form to everything that asks for a plane (sheet metal, offsets, a sketch on it,
//! solidcraft#13331). A B-spline (or a NURBS with positive weights) lies in the hull of its
//! control points, so where those lie within `d` of one plane the wall does too: each wall whose
//! net is that flat ([`plane_within`], `IsPlanar` within a hundredth of the B-rep's tolerance,
//! [`wall_flatness`]) takes the plane, and its UV trims are made again from its edges' 3D curves
//! (`ReplaceSurface` with `bCreateUVTrimCurves`).

use crate::blend::blend_corner::on_face::{bezier_pieces, Hom};
use crate::blend::fillet_cliff_overflow::{plane_within, PlaneFrame};
use crate::curve::curve::p2::CurveKind;
use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result};
use crate::geom::extent2d::Extent2d;
use crate::geom::solution_array::{SolutionArray, SolutionType};
use crate::geom::tol::contact_tol_3d;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec2, Vec3, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::knots::Side;
use crate::nurbs::math::NOW;
use crate::surface::plane::Plane;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;
use crate::topology::brep::p2::{replace_surface, with_reused_arena_env, OldSurface};
use crate::topology::{Brep, EdgeId, FaceId, ObjectHandle};

/// How far the plane's domain reaches past the wall's control net, as a fraction of its size.
const MARGIN: f64 = 0.01;

/// The share of the B-rep's tolerance a wall's control net may stand off its plane and still be
/// that plane.
const FLAT_SHARE: f64 = 0.01;

/// How far a wall's control net may lie from its plane for the wall to be that plane: a hundredth
/// of the B-rep's tolerance `tol` (`EFF_ZERO` for a tolerance that is not a positive number). A
/// wall flat within `IsPlanar`'s scaled zero of the box is its plane whatever this gives.
///
/// Sections drawn to a few decimals put their corners a few 1e-9 off the plane a wall was meant
/// to lie in (a pleat's sides at ±4.5° with corners given to 8 decimals: 1.0e-9 to 5.2e-9), over
/// `IsPlanar`'s scaled zero of the box (1e-12 times its size, about 2e-10 for a 170 mm loft), so
/// such a wall stayed a B-spline. The wall lies in the hull of its control net (positive
/// weights), so within the net's distance of the plane through the middle of the net's box, and
/// taking the plane moves it by no more. A skin's edges are its walls' boundary curves, on the
/// B-spline, so they lie within that hundredth of the tolerance of the plane: far inside their
/// tolerance (the skin is checked after, in the tests).
pub(crate) fn wall_flatness(tol: f64) -> f64 {
    let share = tol * FLAT_SHARE;
    if share.is_finite() && share > 0.0 {
        share
    } else {
        EFF_ZERO
    }
}

/// Each of `faces` of `b` whose surface is a flat B-spline made that plane, its natural normal
/// the way the B-spline's points, its UV trims made from its edges. A face that is not flat, has
/// no clear side, or whose replacement fails is left as it was (the replacement is rolled back):
/// a skin that builds never fails here. Returns the faces made planes.
///
/// The whole pass runs on one snapshot of `b` (not upstream, #32999): a snapshot copies the
/// whole B-rep, so one taken for each face made a skin of `n` flat walls cost `n` copies of
/// `n` faces (a loft through two zigzags of 800 lines spent 1.3 s here). When every flat face
/// is replaced, that is the result, the same one face-by-face rollbacks keep, since each
/// replacement then runs on the same B-rep. When one fails, the snapshot is put back and the
/// faces are replaced again one at a time, each rolled back on its own failure
/// ([`flat_walls_one_by_one`]), as before. Each replacement notifies through the kernel's
/// reused records ([`with_reused_arena_env`]), not a record for every object of `b` made
/// again for each face.
///
/// # Errors
///
/// Those of [`Brep::snapshot`] only.
pub fn flat_walls_as_planes(k: &mut Kernel, b: &mut Brep, faces: &[FaceId]) -> Result<Vec<FaceId>> {
    let flat = wall_flatness(b.tolerance());
    let planes: Vec<(FaceId, Surface)> = faces
        .iter()
        .filter_map(|&f| Some((f, wall_plane(k, b, f, flat)?)))
        .collect();
    if planes.is_empty() {
        return Ok(Vec::new());
    }
    k.work_counters.add_flat_wall_snapshot();
    let all = b.with_rollback(
        |b| {
            let mut made = Vec::new();
            for (f, plane) in &planes {
                replace_wall(k, b, *f, plane.clone())?;
                made.push(*f);
            }
            Ok(made)
        },
        Result::is_ok,
    );
    match all {
        Ok(made) => Ok(made),
        Err(_) => Ok(flat_walls_one_by_one(k, b, planes)),
    }
}

/// [`flat_walls_as_planes`] one face at a time: each replacement on its own snapshot, rolled
/// back when it fails.
fn flat_walls_one_by_one(
    k: &mut Kernel,
    b: &mut Brep,
    planes: Vec<(FaceId, Surface)>,
) -> Vec<FaceId> {
    let mut made = Vec::new();
    for (f, plane) in planes {
        k.work_counters.add_flat_wall_snapshot();
        if b.with_rollback(|b| replace_wall(k, b, f, plane), Result::is_ok)
            .is_ok()
        {
            made.push(f);
        }
    }
    made
}

/// The plane face `f` of `b` lies in, when its surface is a flat B-spline within `flat`
/// ([`flat_spline_plane_within`], else [`flat_spline_plane`]).
fn wall_plane(k: &Kernel, b: &Brep, f: FaceId, flat: f64) -> Option<Surface> {
    b.face(f)
        .ok()
        .and_then(|face| face.surface.as_ref())
        .and_then(|s| flat_spline_plane_within(k, s, flat).or_else(|| flat_spline_plane(k, s)))
}

/// Face `f` of `b` given the surface `plane`, its old surface deleted and its UV trims made from
/// its edges ([`replace_surface`]), notifying through the kernel's reused records.
fn replace_wall(k: &mut Kernel, b: &mut Brep, f: FaceId, plane: Surface) -> Result<()> {
    with_reused_arena_env(k, b, |k, b, env| {
        let face_ref = (env.key_of)(EntityRef::Face(f));
        replace_surface(k, b, env, f, plane, face_ref, OldSurface::Delete, true).map(|_| ())
    })
}

/// The plane's axes in `frame` with its natural normal (x × y) the way `normal` points (the
/// B-spline's, which `plane_of`'s may oppose): `frame`'s, or with y reversed. `None` when
/// `normal` does not lie along the plane's: no clear side.
fn axes(frame: &PlaneFrame, normal: Vec3) -> Option<(Vec3, Vec3)> {
    let side = normal.dot(frame.z);
    if side.abs() < 0.5 {
        None
    } else if side > 0.0 {
        Some((frame.x, frame.y))
    } else {
        Some((frame.x, -frame.y))
    }
}

/// The plane of a B-spline surface lying in one: axes so that its natural
/// normal (x × y) points the way the B-spline's does at the middle of its domain, over the box
/// of its control points in the plane with a margin. `None` otherwise.
pub fn flat_spline_plane(k: &Kernel, surface: &Surface) -> Option<Surface> {
    flat_spline_plane_within(k, surface, EFF_ZERO)
}

/// [`flat_spline_plane`] for a control net within `tol_3d` of its plane ([`plane_within`]).
pub fn flat_spline_plane_within(k: &Kernel, surface: &Surface, tol_3d: f64) -> Option<Surface> {
    let SurfaceKind::BSpline(spline) = surface.kind() else {
        return None;
    };
    let frame = plane_within(k, surface, tol_3d).ok()??;
    let middle = surface
        .natural_uv_domain_with_nurb(k)
        .ok()?
        .evaluate(0.5, 0.5);
    let normal = surface
        .evaluate_normal(k, middle, Side::Left, Side::Left)
        .ok()?;
    let (x, y) = axes(&frame, normal)?;
    let (_, _, points) = spline.control_points().ok()?;
    let (mut u0, mut v0) = (f64::INFINITY, f64::INFINITY);
    let (mut u1, mut v1) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for p in points {
        let w = if p.w == NOW { 1.0 } else { p.w };
        if w.is_nan() || w <= 0.0 {
            return None;
        }
        let d = Vec3::new(p.x / w, p.y / w, p.z / w) - frame.origin;
        let (u, v) = (d.dot(x), d.dot(y));
        (u0, u1, v0, v1) = (u0.min(u), u1.max(u), v0.min(v), v1.max(v));
    }
    let size = (u1 - u0).max(v1 - v0);
    if !size.is_finite() || size <= 0.0 {
        return None;
    }
    let m = MARGIN * size;
    let domain = Extent2d::from_bounds(u0 - m, v0 - m, u1 + m, v1 + m);
    Some(Surface::from(Plane::new(
        frame.origin,
        x,
        y,
        Vec2::new(1.0, 1.0),
        &domain,
    )))
}

const OP_UNFOLDED: &str = "sweep::skin_flat_walls::check_skin_face_unfolded";

/// Checks whether any two distinct boundary edges of a planar face intersect away from
/// their shared vertices (a self-crossing boundary loop such as a planar bowtie).
fn planar_face_edges_cross(k: &Kernel, b: &Brep, face: FaceId) -> Result<bool> {
    let mut edges = Vec::new();
    let mut prev_loop_edges = Vec::new();
    for &l in &b.face(face)?.loops {
        let loop_edges = &b.loop_(l)?.edges;
        let n = loop_edges.len();
        for (idx, le) in loop_edges.iter().enumerate() {
            if prev_loop_edges.contains(&le.edge) {
                // Two loops of the face along one edge: by itself no proof of a fold.
                continue;
            }
            let next = loop_edges.get((idx + 1) % n.max(1));
            // (The one edge of a loop, a full circle, is its own next edge.)
            if n > 1 && next.is_some_and(|nx| nx.edge == le.edge) {
                // Consecutive traversal of the same edge is a zero-area spike/fin
                // (e.g. a folded lobe collapsed onto one edge by stitching).
                return Ok(true);
            }
            if edges.contains(&le.edge) {
                // Allow a legitimate seam/bridge edge traversed once in each direction
                // inside a single loop (e.g. a closed planar annulus from Ends::Joined),
                // separating non-trivial outer and inner boundary chains; reject any
                // same-sense duplicate or >2 uses.
                let mut same_loop_fwd = 0_usize;
                let mut same_loop_rev = 0_usize;
                for other in loop_edges {
                    if other.edge == le.edge {
                        if other.forward {
                            same_loop_fwd += 1;
                        } else {
                            same_loop_rev += 1;
                        }
                    }
                }
                if same_loop_fwd != 1 || same_loop_rev != 1 {
                    return Ok(true);
                }
                continue;
            }
            edges.push(le.edge);
        }
        for le in loop_edges {
            if !prev_loop_edges.contains(&le.edge) {
                prev_loop_edges.push(le.edge);
            }
        }
    }
    for (ii, &e1) in edges.iter().enumerate() {
        k.check_cancelled(OP_UNFOLDED)?;
        for &e2 in edges.get(ii.saturating_add(1)..).unwrap_or(&[]) {
            if !edges_meet(k, b, e1, e2)?.is_empty() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// How two edges of a face meet.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Meeting {
    /// They run along each other.
    Along,
    /// At one point, given by the parameters of the one's curve and the other's.
    At(f64, f64),
}

/// Where the edges `e1` and `e2` of `b` meet away from the vertices they share.
fn edges_meet(k: &Kernel, b: &Brep, e1: EdgeId, e2: EdgeId) -> Result<Vec<Meeting>> {
    use solidcore_kernel::topology::edge as tedge;

    k.check_cancelled(OP_UNFOLDED)?;
    let (ed1, ed2) = (b.edge(e1)?, b.edge(e2)?);
    let (Some(c1), Some(c2)) = (ed1.curve.as_ref(), ed2.curve.as_ref()) else {
        return Ok(Vec::new());
    };
    let tol = ed1.tolerance.max(ed2.tolerance).max(b.tolerance());
    let v1s = tedge::start_vertex(b, e1)?;
    let v1e = tedge::end_vertex(b, e1)?;
    let v2s = tedge::start_vertex(b, e2)?;
    let v2e = tedge::end_vertex(b, e2)?;
    let mut shared = Vec::new();
    for v in [v1s, v1e].into_iter().flatten() {
        if v2s == Some(v) || v2e == Some(v) {
            let vertex = b.vertex(v)?;
            shared.push((vertex.point, vertex.tolerance));
        }
    }
    let Some(found) = solidcore_kernel::error::ignored(c1.global_curve_intersect::<ObjectHandle>(
        k,
        &ed1.interval,
        c2,
        &ed2.interval,
        tol,
        &CurveIntersectOptions::default(),
    ))?
    else {
        return Ok(Vec::new());
    };
    curve_meetings(k, c1, c2, &found, tol, &shared)
}

/// Meetings away from the shared vertices, whether or not the edges have been built.
fn curve_meetings(
    k: &Kernel,
    c1: &Curve,
    c2: &Curve,
    found: &SolutionArray<ObjectHandle>,
    tol: f64,
    shared: &[(Vec3, f64)],
) -> Result<Vec<Meeting>> {
    let mut meetings = Vec::new();
    for sol in found.as_slice() {
        if sol.solution_type == SolutionType::RangeOfValues {
            let s1 = sol.start.param(0)?;
            let e1_p = sol.end.param(0)?;
            let Some(p_start) = solidcore_kernel::error::ignored(c1.evaluate_point(k, s1))? else {
                continue;
            };
            let Some(p_end) = solidcore_kernel::error::ignored(c1.evaluate_point(k, e1_p))? else {
                continue;
            };
            if p_start.distance(p_end) > 2.0 * tol {
                meetings.push(Meeting::Along);
            }
            continue;
        }
        let s1 = sol.start.param(0)?;
        let s2 = sol.start.param(1)?;
        let Some(p1) = solidcore_kernel::error::ignored(c1.evaluate_point(k, s1))? else {
            continue;
        };
        let Some(p2) = solidcore_kernel::error::ignored(c2.evaluate_point(k, s2))? else {
            continue;
        };
        if p1.distance(p2) > 2.0 * tol {
            continue;
        }
        let at_shared_vertex = shared
            .iter()
            .any(|&(point, zone)| p1.distance(point) <= 2.0 * (zone.max(tol) + tol));
        if !at_shared_vertex {
            meetings.push(Meeting::At(s1, s2));
        }
    }
    Ok(meetings)
}

/// Whether two edges of the flat wall `face` that lie on the profile curves `sections` cross each
/// other: the wall is then two pieces that touch where they cross, one the other way up. Its
/// rulings may cross, as at a step whose edge turns round
/// ([`crate::sweep::api_surfaces::refuse_folded_wall`]); that is not asked here.
///
/// # Errors
///
/// A cancellation ([`crate::SolidError::is_cancelled`]), and those of the queries.
fn sections_cross_on_flat_wall(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    sections: &[Option<&Curve>],
) -> Result<bool> {
    let f = b.face(face)?;
    let Some(surface) = f.surface.as_ref() else {
        return Ok(false);
    };
    let flat = matches!(surface.kind(), SurfaceKind::Plane(_))
        || surface.is_planar(k, b.tolerance())?.is_planar;
    if !flat {
        return Ok(false);
    }
    let mut edges = Vec::new();
    for &l in &f.loops {
        edges.extend(b.loop_(l)?.edges.iter().map(|le| le.edge));
    }
    for (i, &e1) in edges.iter().enumerate() {
        for &e2 in edges.get(i.saturating_add(1)..).unwrap_or(&[]) {
            if e1 != e2
                && edges_cross(k, b, e1, e2)?
                && on_a_section(k, b, e1, sections)?
                && on_a_section(k, b, e2, sections)?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether the edges `e1` and `e2` of `b` cross at a point inside both, going different ways there:
/// two that only touch leave the wall between them one way up.
fn edges_cross(k: &Kernel, b: &Brep, e1: EdgeId, e2: EdgeId) -> Result<bool> {
    let (Some(c1), Some(c2)) = (b.edge(e1)?.curve.as_ref(), b.edge(e2)?.curve.as_ref()) else {
        return Ok(false);
    };
    Ok(!crossings_at(k, c1, c2, edges_meet(k, b, e1, e2)?)?.is_empty())
}

/// Endpoints and full-multiplicity interior spline knots where continuity
/// subdivision can split a profile curve into separate edges, each with its parameter.
fn curve_joints(k: &Kernel, c: &Curve) -> Result<Vec<(Point3, f64)>> {
    let ends = c.ends(k)?;
    let ivl = c.natural_interval();
    let mut joints = vec![(ends.start, ivl.min()), (ends.end, ivl.max())];
    if let CurveKind::BSpline(bs) = c.kind() {
        let degree = bs.degree()?;
        let (knots, mults) = bs.knots(None)?;
        let inner = knots.len().saturating_sub(2);
        for (&u, &mult) in knots
            .iter()
            .skip(1)
            .take(inner)
            .zip(mults.iter().skip(1).take(inner))
        {
            if mult >= degree {
                let pt = bs.evaluate(u, 0, true, false)?;
                if let Some(&v) = pt.first() {
                    joints.push((Point3::new(v.x, v.y, v.z), u));
                }
            }
        }
    }
    Ok(joints)
}

/// Where two sides of a profile meet, by the parameters of the one and the other.
pub(super) struct SidesMet {
    /// Where they cross away from the joints they share.
    pub(super) crossings: Vec<[f64; 2]>,
    /// The joints they share.
    pub(super) joints: Vec<[f64; 2]>,
}

/// Only a joint shared by both curves is skipped. An end of one curve can
/// still lie on the smooth interior of another when a side is drawn in pieces.
pub(super) fn sides_cross(k: &Kernel, a: &Curve, b: &Curve, tol: f64) -> Result<SidesMet> {
    let joints_a = curve_joints(k, a)?;
    let joints_b = curve_joints(k, b)?;
    // Use the same contact rule as the swept walls. Rounding a tangent
    // arc's radius can put two roots well outside the shared vertex zone
    // even though the overlap is smaller than the contact tolerance.
    let found = a.global_curve_intersect_in_contact::<ObjectHandle>(
        k,
        &a.natural_interval(),
        b,
        &b.natural_interval(),
        tol,
        &CurveIntersectOptions::default(),
        contact_tol_3d(k),
    )?;
    let (mut shared, mut joints) = (Vec::new(), Vec::new());
    for (p, t) in joints_a {
        if let Some((_, u)) = joints_b.iter().find(|(q, _)| p.distance(*q) <= tol) {
            shared.push((p, tol));
            joints.push([t, *u]);
        }
    }
    let meetings = curve_meetings(k, a, b, &found, tol, &shared)?;
    Ok(SidesMet {
        crossings: crossings_at(k, a, b, meetings)?,
        joints,
    })
}

/// Those of `meetings` that are crossings: isolated, with distinct tangent lines.
fn crossings_at(
    k: &Kernel,
    c1: &Curve,
    c2: &Curve,
    meetings: Vec<Meeting>,
) -> Result<Vec<[f64; 2]>> {
    let mut crossings = Vec::new();
    for meeting in meetings {
        let Meeting::At(t1, t2) = meeting else {
            continue;
        };
        let way = |c: &Curve, t: f64| -> Result<Option<Vec3>> {
            let along = c.evaluate(k, t, 1, true, true)?;
            let unit = along.get(1).and_then(|d| d.length_and_unit());
            Ok(unit.map(|(_, d)| d))
        };
        let Some((d1, d2)) = way(c1, t1)?.zip(way(c2, t2)?) else {
            continue;
        };
        if d1.cross(d2).length() > EFF_ZERO_SQRT {
            crossings.push([t1, t2]);
        }
    }
    Ok(crossings)
}

/// Whether the edge `e` lies on one of the profile curves `sections` ([`straight_on`]).
fn on_a_section(k: &Kernel, b: &Brep, e: EdgeId, sections: &[Option<&Curve>]) -> Result<bool> {
    let edge = b.edge(e)?;
    let Some(curve) = edge.curve.as_ref() else {
        return Ok(false);
    };
    let ends = [edge.interval.min(), edge.interval.max()];
    straight_on(k, curve, ends, edge.tolerance.max(b.tolerance()), sections)
}

/// Whether `curve` between the parameters `ends` is straight within `tol` and the whole of it lies
/// on one of the curves `sections`, both proved by control points: a rational Bezier piece with positive weights lies
/// in the hull of its control points, so a piece whose control points all stand within the
/// tolerance of a line does too. The profile's consecutive pieces along the edge's line join end
/// to end, so between the first and the last of their ends they pass beside every point of the
/// line, and the curve is on the profile where its two ends lie between those.
///
/// A curved one is not proved on a profile, and answers no. Two profiles in different planes
/// meet a flat wall in straight lines, so such a wall has only straight ones.
///
/// # Errors
///
/// A cancellation ([`crate::SolidError::is_cancelled`]), and those of the queries.
fn straight_on(
    k: &Kernel,
    curve: &Curve,
    ends: [f64; 2],
    tol: f64,
    sections: &[Option<&Curve>],
) -> Result<bool> {
    let start = curve.evaluate_point(k, ends[0])?;
    let end = curve.evaluate_point(k, ends[1])?;
    let Some((length, along)) = (end - start).length_and_unit() else {
        return Ok(false);
    };
    // How far along the edge's line each control point of a piece lies; none if one is off it.
    let on_line = |piece: &[Hom], tol: f64| -> Option<Vec<f64>> {
        piece
            .iter()
            .map(|h| {
                let from = Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]) - start;
                (from.cross(along).length() <= tol).then(|| from.dot(along))
            })
            .collect()
    };
    let Some(own) = bezier_pieces(k, curve)? else {
        return Ok(false);
    };
    if own.iter().any(|piece| on_line(piece, tol).is_none()) {
        return Ok(false);
    }
    for section in sections.iter().flatten() {
        let mut reach: Option<[f64; 2]> = None;
        for piece in bezier_pieces(k, section)?.unwrap_or_default() {
            let along = on_line(&piece, 2.0 * tol);
            let ends = along.and_then(|a| Some([*a.first()?, *a.last()?]));
            reach = ends.map(|[p, q]| {
                let [low, high] = reach.unwrap_or([p, p]);
                [low.min(p).min(q), high.max(p).max(q)]
            });
            if reach.is_some_and(|[low, high]| low <= 2.0 * tol && high >= length - 2.0 * tol) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether any section curve in `curves_3d` crosses itself away from a simple closed curve's
/// start/end seam. Used by [`crate::sweep::api_surfaces::refuse_folded_wall`] so a loft from a
/// curve intentionally drawn with a self-crossing loop still builds while section-pairing folds
/// (such as a bowtie between two lines) remain refused (#33629 review).
///
/// # Errors
///
/// A cancellation ([`crate::SolidError::is_cancelled`]).
pub fn any_section_crosses_itself(
    k: &Kernel,
    curves_3d: &[Option<&Curve>],
    tol: f64,
) -> Result<bool> {
    use solidcore_kernel::curve::curve::CurveKind;

    for curve in curves_3d.iter().flatten() {
        k.check_cancelled(OP_UNFOLDED)?;
        if matches!(
            curve.kind(),
            CurveKind::Line(_) | CurveKind::Conic(_) | CurveKind::Hyperbola(_)
        ) {
            continue;
        }
        let ivl = curve.natural_interval();
        let span = ivl.max() - ivl.min();
        if !(span.is_finite() && span > 0.0) {
            continue;
        }
        let Some(sols) = solidcore_kernel::error::ignored(
            curve.global_curve_self_intersect::<ObjectHandle>(k, &ivl, tol, None, None),
        )?
        else {
            continue;
        };
        let eps_t = EFF_ZERO_SQRT * span.max(1.0);
        for sol in sols.as_slice() {
            if sol.solution_type == SolutionType::RangeOfValues {
                let Ok(s1) = sol.start.param(0) else {
                    continue;
                };
                let Ok(e1) = sol.end.param(0) else {
                    continue;
                };
                let Some(p_start) = solidcore_kernel::error::ignored(curve.evaluate_point(k, s1))?
                else {
                    continue;
                };
                let Some(p_end) = solidcore_kernel::error::ignored(curve.evaluate_point(k, e1))?
                else {
                    continue;
                };
                if p_start.distance(p_end) > 2.0 * tol {
                    return Ok(true);
                }
                continue;
            }
            let (Ok(t1), Ok(t2)) = (sol.start.param(0), sol.start.param(1)) else {
                continue;
            };
            let lo = t1.min(t2);
            let hi = t1.max(t2);
            if hi - lo <= eps_t {
                continue;
            }
            // A simple closed curve meets itself only at its endpoints (`min` and `max`).
            if lo <= ivl.min() + eps_t && hi >= ivl.max() - eps_t {
                continue;
            }
            let Some(p1) = solidcore_kernel::error::ignored(curve.evaluate_point(k, t1))? else {
                continue;
            };
            let Some(p2) = solidcore_kernel::error::ignored(curve.evaluate_point(k, t2))? else {
                continue;
            };
            if p1.distance(p2) <= 2.0 * tol {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Refuses a skinned side face that is proved to fold or cross itself (a self-crossing
/// planar boundary loop after flattening, or a B-spline face whose normal reverses over its
/// parameter box) with [`solidcore_kernel::error::sweep::SweepFailure::LoftWallsFold`].
/// A face the check cannot judge, for whatever reason, is no proof: the skin stays as built.
///
/// # Errors
///
/// [`solidcore_kernel::error::sweep::SweepFailure::LoftWallsFold`] when a fold or
/// self-crossing is proved; a cancellation ([`crate::SolidError::is_cancelled`]).
pub fn check_skin_face_unfolded(k: &Kernel, b: &Brep, face: FaceId) -> Result<()> {
    use solidcore_kernel::error::sweep::SweepFailure;
    use solidcore_kernel::error::SolidError;

    match skin_face_folds(k, b, face) {
        Ok(true) => Err(SolidError::sweep(
            OP_UNFOLDED,
            SweepFailure::LoftWallsFold { section: 0 },
        )),
        Err(e) if e.is_cancelled() => Err(e),
        Ok(false) | Err(_) => Ok(()),
    }
}

/// Refuses a flat side face two of whose profiles (`sections`) cross each other on it
/// ([`sections_cross_on_flat_wall`]), unless a profile curve was drawn crossing itself. A face the
/// check cannot judge stays as built.
///
/// # Errors
///
/// [`solidcore_kernel::error::sweep::SweepFailure::LoftWallsFold`] for such a face; a
/// cancellation ([`crate::SolidError::is_cancelled`]).
pub fn refuse_crossed_sections(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    sections: &[Option<&Curve>],
) -> Result<()> {
    use solidcore_kernel::error::sweep::SweepFailure;
    use solidcore_kernel::error::SolidError;

    match sections_cross_on_flat_wall(k, b, face, sections) {
        Ok(true) if !any_section_crosses_itself(k, sections, b.tolerance())? => Err(
            SolidError::sweep(OP_UNFOLDED, SweepFailure::LoftWallsFold { section: 0 }),
        ),
        Err(e) if e.is_cancelled() => Err(e),
        Ok(_) | Err(_) => Ok(()),
    }
}

/// Whether [`check_skin_face_unfolded`]'s proof holds for `face`.
fn skin_face_folds(k: &Kernel, b: &Brep, face: FaceId) -> Result<bool> {
    use solidcore_kernel::offset::construction::sheets::surface_folds;

    let Ok(f) = b.face(face) else {
        return Ok(false);
    };
    let Some(surface) = f.surface.as_ref() else {
        return Ok(false);
    };
    match surface.kind() {
        SurfaceKind::Plane(_) => planar_face_edges_cross(k, b, face),
        SurfaceKind::BSpline(bs) => {
            let Some(nurb) = bs.gw_nurb() else {
                return Ok(false);
            };
            let dom = solidcore_kernel::topology::face::p2::uv_domain(b, face)?;
            let (u0, u1, v0, v1) = (dom.u_min(), dom.u_max(), dom.v_min(), dom.v_max());
            let (du, dv) = (u1 - u0, v1 - v0);
            if !(du.is_finite() && dv.is_finite() && du > 0.0 && dv > 0.0) {
                return Ok(false);
            }
            let plane_normal = surface
                .is_planar(k, b.tolerance())
                .ok()
                .filter(|p| p.is_planar)
                .and_then(|p| p.normal.unitize().ok());
            surface_folds(k, nurb, Some([u0, u1, v0, v1]), plane_normal)
        }
        _ => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::{axes, check_skin_face_unfolded, planar_face_edges_cross, straight_on};
    use crate::blend::fillet_cliff_overflow::PlaneFrame;
    use crate::curve::curve::Curve;
    use crate::kernel::Kernel;
    use crate::mass::integrator::properties::brep_volume_default;
    use crate::math::det;
    use crate::math::Point3;
    use crate::math::Vec3;
    use crate::nurbs::b_spline_curve::BSplineCurveForm;
    use crate::primitive::api_curves::{
        create_arc, create_canonical_curve, create_line_segment, CanonicalCurveParams,
    };
    use crate::primitive::api_primitives::create_planar_circle;
    use crate::surface::surface::p2::SurfaceKind;
    use crate::sweep::api_surfaces::{create_skin_primitive, SkinPrimitive};
    use crate::topology::brep::validation::{check_brep, CheckLevel};

    fn line(a: [f64; 3], b: [f64; 3]) -> Curve {
        Curve::from(
            create_line_segment(Point3::new(a[0], a[1], a[2]), Point3::new(b[0], b[1], b[2]))
                .expect("line"),
        )
    }

    /// The Bezier curve through the plane z = 0 with the control points `points`.
    fn bezier(points: &[[f64; 2]]) -> Curve {
        let points: Vec<Point3> = points
            .iter()
            .map(|p| Point3::new(p[0], p[1], 0.0))
            .collect();
        Curve::from(
            create_canonical_curve(&CanonicalCurveParams {
                points: &points,
                knots: &[0.0, 1.0],
                knot_multiplicities: &[points.len(); 2],
                weights: None,
                degree: points.len() - 1,
                form: BSplineCurveForm::Unspecified,
            })
            .expect("curve"),
        )
    }

    /// #41818: an edge lies on a profile by its control points, not by two points of it. The
    /// parabola y = (x - 1/4)(x - 5/8) meets the line y = 0 at the two shares of its length that
    /// once stood for all of it; neither lies on the other. A piece of a line does, whichever way
    /// it runs, also where the profile's own curve is a spline that is straight.
    #[test]
    fn an_edge_that_meets_a_profile_twice_is_not_on_it() {
        let k = Kernel::default();
        let on = |curve: &Curve, ends: [f64; 2], section: &Curve| {
            straight_on(&k, curve, ends, 1e-6, &[None, Some(section)]).expect("answer")
        };
        let whole = |c: &Curve| [c.natural_interval().min(), c.natural_interval().max()];
        let axis = line([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        let parabola = bezier(&[[0.0, 0.15625], [0.5, -0.28125], [1.0, 0.28125]]);
        for share in [0.25, 0.625] {
            let p = parabola.evaluate_point(&k, share).expect("point");
            assert!((p.x - share).abs() < 1e-15 && p.y.abs() < 1e-15, "{p:?}");
        }
        assert!(!on(&axis, whole(&axis), &parabola));
        assert!(!on(&parabola, whole(&parabola), &axis));
        // Straight, its points unevenly spaced.
        let straight = bezier(&[[-1.0, 0.0], [0.0, 0.0], [0.5, 0.0], [3.0, 0.0]]);
        for long in [&straight, &line([3.0, 0.0, 0.0], [-1.0, 0.0, 0.0])] {
            assert!(on(&axis, whole(&axis), long));
            assert!(!on(long, whole(long), &axis));
        }
        assert!(on(&straight, whole(&straight), &straight));
        let ahead = line([0.5, 0.0, 0.0], [1.5, 0.0, 0.0]);
        assert!(!on(&axis, whole(&axis), &ahead));
        assert!(!on(
            &axis,
            whole(&axis),
            &line([0.0, 1e-3, 0.0], [1.0, 1e-3, 0.0])
        ));
    }

    /// The square of half side `h` about the Z axis at height `z`, counter-clockwise.
    fn square(h: f64, z: f64) -> Vec<Curve> {
        square_by(h, z, false, |p| p)
    }

    /// The square of half side `h` at height `z`, clockwise when `cw`, each corner moved by `to`.
    fn square_by(h: f64, z: f64, cw: bool, to: impl Fn([f64; 3]) -> [f64; 3]) -> Vec<Curve> {
        let mut c = vec![[-h, -h, z], [h, -h, z], [h, h, z], [-h, h, z]];
        if cw {
            c.reverse();
        }
        let c: Vec<[f64; 3]> = c.into_iter().map(to).collect();
        c.iter()
            .zip(c.iter().cycle().skip(1))
            .map(|(&a, &b)| line(a, b))
            .collect()
    }

    /// A D of size `s` at height `z`: the left half of the square of half side `s` and the half
    /// circle of radius `s` on its right, counter-clockwise.
    fn d_shape(s: f64, z: f64) -> Vec<Curve> {
        vec![
            line([-s, -s, z], [0.0, -s, z]),
            Curve::from(create_arc(Point3::new(0.0, 0.0, z), s, -90.0, 90.0).expect("arc")),
            line([0.0, s, z], [-s, s, z]),
            line([-s, s, z], [-s, -s, z]),
        ]
    }

    /// The capped skin through `sections`, its side faces' count of
    /// planes and B-splines, its volume, after the B-rep check passes.
    fn skin(sections: &[Vec<Curve>], degree: usize) -> (usize, usize, f64) {
        let mut k = Kernel::default();
        let counts: Vec<usize> = sections.iter().map(Vec::len).collect();
        let refs: Vec<Option<&Curve>> = sections.iter().flatten().map(Some).collect();
        let SkinPrimitive {
            mut brep,
            side_faces,
            ..
        } = create_skin_primitive(&mut k, &counts, &refs, degree, true).expect("skin");
        let (mut planes, mut splines) = (0, 0);
        for f in side_faces {
            match brep
                .face(f)
                .expect("face")
                .surface
                .as_ref()
                .expect("surface")
                .kind()
            {
                SurfaceKind::Plane(_) => planes += 1,
                SurfaceKind::BSpline(_) => splines += 1,
                other => panic!("a skin wall on {other:?}"),
            }
        }
        let check = check_brep(&mut k, &mut brep, CheckLevel::Level2).expect("check");
        let failures: Vec<_> = check.failures().collect();
        assert!(
            failures.is_empty(),
            "the skin fails the check: {failures:?}"
        );
        let volume = brep_volume_default(&k, &mut brep, 1e-9).expect("volume");
        (planes, splines, volume)
    }

    /// A frustum's volume: height `h` between similar ends of areas `a` and `b`.
    fn frustum(h: f64, a: f64, b: f64) -> f64 {
        h / 3.0 * (a + b + (a * b).sqrt())
    }

    fn near(v: f64, want: f64) -> bool {
        ((v - want) / want).abs() < 1e-6
    }

    /// A ruled skin between two open zigzags of `n` lines (pitch 0.5, height 1, 30 apart, as
    /// the loft in #32999): every wall is flat, so every wall is a plane, and the pass making
    /// them planes takes one snapshot of the B-rep for all of them. One for each wall made a
    /// loft of 800 lines copy the whole B-rep 800 times (1.3 s of its 1.5 s).
    #[test]
    fn a_skin_of_many_flat_walls_makes_them_planes_on_one_snapshot() {
        let n = 40;
        let zigzag = |z: f64| -> Vec<Curve> {
            (0..n)
                .map(|i| {
                    let x = |j: usize| 0.5 * j as f64;
                    let y = |j: usize| (j % 2) as f64;
                    line([x(i), y(i), z], [x(i + 1), y(i + 1), z])
                })
                .collect()
        };
        let sections = [zigzag(0.0), zigzag(30.0)];
        let mut k = Kernel::default();
        let counts: Vec<usize> = sections.iter().map(Vec::len).collect();
        let refs: Vec<Option<&Curve>> = sections.iter().flatten().map(Some).collect();
        let before = k.work_counters.flat_wall_snapshots();
        let SkinPrimitive {
            mut brep,
            side_faces,
            ..
        } = create_skin_primitive(&mut k, &counts, &refs, 1, false).expect("skin");
        assert_eq!(
            k.work_counters.flat_wall_snapshots() - before,
            1,
            "snapshots"
        );
        assert_eq!(side_faces.len(), n, "walls");
        for f in side_faces {
            let surface = brep
                .face(f)
                .expect("face")
                .surface
                .as_ref()
                .expect("surface");
            assert!(
                matches!(surface.kind(), SurfaceKind::Plane(_)),
                "wall {f:?}"
            );
        }
        let check = check_brep(&mut k, &mut brep, CheckLevel::Level2).expect("check");
        let failures: Vec<_> = check.failures().collect();
        assert!(
            failures.is_empty(),
            "the skin fails the check: {failures:?}"
        );
    }

    /// Three squares whose corners line up (half sides 55, 77.5, 100 at z 0, 60, 120): the
    /// quadratic skin's four walls are flat, so they are planes; the solid is the frustum.
    #[test]
    fn a_skin_through_three_squares_in_line_has_planar_walls() {
        let sections = [square(55.0, 0.0), square(77.5, 60.0), square(100.0, 120.0)];
        let want = frustum(120.0, 4.0 * 55.0 * 55.0, 4.0 * 100.0 * 100.0);
        let (planes, splines, volume) = skin(&sections, 2);
        assert_eq!((planes, splines), (4, 0), "planes");
        assert!(near(volume, want), "{volume} vs {want}");
    }

    /// Three squares out of line (55, 80, 100): the walls bend, so they stay B-splines.
    #[test]
    fn a_skin_through_three_squares_out_of_line_keeps_curved_walls() {
        let sections = [square(55.0, 0.0), square(80.0, 60.0), square(100.0, 120.0)];
        let (planes, splines, _) = skin(&sections, 2);
        assert_eq!((planes, splines), (0, 4));
    }

    /// Two D shapes, the top 0.6 of the bottom: the walls on the lines are flat and become
    /// planes, the wall on the arc stays a B-spline; the solid is the frustum.
    #[test]
    fn a_skin_of_lines_and_an_arc_has_planar_walls_on_the_lines() {
        let sections = [d_shape(50.0, 0.0), d_shape(30.0, 50.0)];
        let area = |s: f64| 2.0 * s * s + std::f64::consts::PI * s * s / 2.0;
        let want = frustum(50.0, area(50.0), area(30.0));
        let (planes, splines, volume) = skin(&sections, 1);
        assert_eq!((planes, splines), (3, 1));
        assert!(near(volume, want), "{volume} vs {want}");
    }

    /// The squares in line run clockwise: the walls' B-splines face the other way, and each is
    /// still a plane facing out (the check passes and the volume is positive).
    #[test]
    fn walls_are_planes_whichever_way_the_sections_run() {
        let want = frustum(120.0, 4.0 * 55.0 * 55.0, 4.0 * 100.0 * 100.0);
        for cw in [false, true] {
            let sections = [55.0, 77.5, 100.0]
                .iter()
                .zip([0.0, 60.0, 120.0])
                .map(|(&h, z)| square_by(h, z, cw, |p| p))
                .collect::<Vec<_>>();
            let (planes, splines, volume) = skin(&sections, 2);
            assert_eq!((planes, splines), (4, 0), "cw {cw}");
            assert!(near(volume, want), "cw {cw}: {volume} vs {want}");
        }
    }

    /// A full circle is one edge, its own next one: no fold.
    #[test]
    fn a_wall_bounded_by_one_closed_edge_is_unfolded() {
        let mut k = Kernel::default();
        let disc = create_planar_circle(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0).expect("disc");
        let face = *disc.face_list().first().expect("face");
        let loops = &disc.face(face).expect("face").loops;
        let edges = &disc
            .loop_(*loops.first().expect("loop"))
            .expect("loop")
            .edges;
        assert_eq!((loops.len(), edges.len()), (1, 1));
        assert!(!planar_face_edges_cross(&k, &disc, face).expect("edges"));
        check_skin_face_unfolded(&k, &disc, face).expect("a disc does not fold");
    }

    /// Two loops of a face along one edge (here the disc's one loop, listed twice) are by themselves
    /// no proof of a fold.
    #[test]
    fn two_loops_along_one_edge_are_no_fold() {
        let mut k = Kernel::default();
        let mut disc = create_planar_circle(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0).expect("disc");
        let face = *disc.face_list().first().expect("face");
        let rim = *disc.face(face).expect("face").loops.first().expect("loop");
        disc.face_mut(face).expect("face").loops.push(rim);
        assert_eq!(disc.face(face).expect("face").loops.len(), 2);
        assert!(!planar_face_edges_cross(&k, &disc, face).expect("edges"));
        check_skin_face_unfolded(&k, &disc, face).expect("no fold is proved");
    }

    /// A check that fails proves no fold, so the wall stays; a cancellation goes on.
    #[test]
    fn a_wall_that_cannot_be_judged_is_not_refused() {
        let mut k = Kernel::default();
        let sections = [square(1.0, 0.0), square(1.0, 2.0)];
        let refs: Vec<Option<&Curve>> = sections.iter().flatten().map(Some).collect();
        let skin = create_skin_primitive(&mut k, &[4, 4], &refs, 1, true).expect("skin");
        let mut disc = create_planar_circle(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0).expect("disc");
        let face = *disc.face_list().first().expect("face");
        let wall = *disc.face(face).expect("face").loops.first().expect("loop");
        // An edge of the prism, which the disc's B-rep does not have.
        let strange = skin
            .side_faces
            .iter()
            .flat_map(|&f| &skin.brep.face(f).expect("face").loops)
            .flat_map(|&l| &skin.brep.loop_(l).expect("loop").edges)
            .copied()
            .find(|e| disc.edge(e.edge).is_err())
            .expect("an edge the disc has not");
        disc.loop_mut(wall).expect("loop").edges.push(strange);
        assert!(planar_face_edges_cross(&k, &disc, face).is_err());
        check_skin_face_unfolded(&k, &disc, face).expect("no fold is proved");

        k.set_cancel_token(crate::CancelToken::after_polls(1));
        let stopped =
            check_skin_face_unfolded(&k, &skin.brep, skin.side_faces[0]).expect_err("cancelled");
        assert!(stopped.is_cancelled(), "{stopped}");
    }

    /// The plane's normal follows the B-spline's whichever way `plane_of`'s points: kept along
    /// it, y reversed against it, none across it. (The skins above all meet the first: their
    /// `IsPlanar` normal already agrees.)
    #[test]
    fn the_plane_faces_the_way_the_spline_does() {
        let frame = PlaneFrame {
            origin: Point3::new(1.0, 2.0, 3.0),
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 1.0, 0.0),
            z: Vec3::new(0.0, 0.0, 1.0),
        };
        for normal in [
            frame.z,
            -frame.z,
            Vec3::new(0.6, 0.0, 0.8),
            Vec3::new(0.0, -0.6, -0.8),
        ] {
            let (x, y) = axes(&frame, normal).expect("a clear side");
            assert!(x.cross(y).dot(normal) > 0.5, "{normal:?}");
        }
        assert!(axes(&frame, Vec3::new(1.0, 0.0, 0.0)).is_none());
        assert!(axes(&frame, Vec3::new(0.0, 0.9, 0.3)).is_none());
    }

    /// A duct twenty times the size (half sides 1100 / 1550 / 2000, 2.4 m long) turned about an
    /// oblique axis: rounding in the skin's net grows with its size and the tilt, and the walls
    /// are still found flat.
    #[test]
    fn a_large_tilted_skin_still_has_planar_walls() {
        let (axis, angle): ([f64; 3], f64) = ([1.0, 2.0, 3.0], 37f64.to_radians());
        let n = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
        let a = [axis[0] / n, axis[1] / n, axis[2] / n];
        let (s, c) = det::sin_cos(angle);
        // Rodrigues: p cos + (a × p) sin + a (a · p)(1 − cos)
        let turn = move |p: [f64; 3]| {
            let d = a[0] * p[0] + a[1] * p[1] + a[2] * p[2];
            let x = [
                a[1] * p[2] - a[2] * p[1],
                a[2] * p[0] - a[0] * p[2],
                a[0] * p[1] - a[1] * p[0],
            ];
            [0, 1, 2].map(|i| p[i] * c + x[i] * s + a[i] * d * (1.0 - c))
        };
        let sections = [1100.0, 1550.0, 2000.0]
            .iter()
            .zip([0.0, 1200.0, 2400.0])
            .map(|(&h, z)| square_by(h, z, false, turn))
            .collect::<Vec<_>>();
        let want = frustum(2400.0, 4.0 * 1100.0 * 1100.0, 4.0 * 2000.0 * 2000.0);
        let (planes, splines, volume) = skin(&sections, 2);
        assert_eq!((planes, splines), (4, 0));
        assert!(near(volume, want), "{volume} vs {want}");
    }

    /// The squares in line turned 4.5° about their axis, each corner drawn to 8 decimals as a
    /// sketch command gives it (a pleat's sections: the corners 1e-9 to 5e-9 off the planes the
    /// walls are meant to lie in, over `IsPlanar`'s scaled zero of about 2e-10): the walls are
    /// still flat within a hundredth of the tolerance, so they are planes. Corners moved 1e-6 off
    /// their planes, a tenth of the tolerance, leave the walls B-splines.
    #[test]
    fn walls_drawn_to_a_few_decimals_are_planes() {
        let (s, c) = det::sin_cos(4.5f64.to_radians());
        let drawn = move |off: f64| {
            move |p: [f64; 3]| {
                let round = |x: f64| (x * 1e8).round() / 1e8;
                // (`off` along the corner's own diagonal, out of both its walls' planes)
                let (x, y) = (p[0] + off * p[0].signum(), p[1] + off * p[1].signum());
                [round(x * c - y * s), round(x * s + y * c), p[2]]
            }
        };
        let skin_of = |off: f64| {
            let sections = [55.0, 77.5, 100.0]
                .iter()
                .zip([0.0, 60.0, 120.0])
                .enumerate()
                .map(|(i, (&h, z))| square_by(h, z, false, drawn(if i == 1 { off } else { 0.0 })))
                .collect::<Vec<_>>();
            skin(&sections, 2)
        };
        let want = frustum(120.0, 4.0 * 55.0 * 55.0, 4.0 * 100.0 * 100.0);
        let (planes, splines, volume) = skin_of(0.0);
        assert_eq!((planes, splines), (4, 0), "drawn to 8 decimals");
        assert!(near(volume, want), "{volume} vs {want}");
        let (planes, splines, _) = skin_of(1e-6);
        assert_eq!((planes, splines), (0, 4), "1e-6 off");
    }
}
