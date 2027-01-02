//! (not upstream, #33722) Faces of a solid that cross: an edge that runs through the inside of
//! one of the body's faces.
//!
//! Upstream's `SmBrep::AssertValid` tests each face, loop, edge and vertex on its own and never
//! one face against another (its `ContainsCoincidentTopology`, test 15, is commented out and finds
//! only coincident topology, not crossings), so a body whose faces run through each other passes
//! every level of [`super::check_brep`]. [`first_crossing`] is the test of that, asked for on its
//! own: it is not part of the check, which runs after every feature, because it costs a
//! curve/surface solve for every edge that lies against a face it does not bound (an edge of a
//! joined segment, a loft or a thread lies along its neighbours), several times the check's own
//! time on such bodies. The operations that join bodies without intersecting them prove the
//! bodies apart first (`boolean::apart`), so the test is for a body asked about, not for each
//! result.
//!
//! Where two faces of a closed body cross, the curve along which they cross either closes inside
//! both faces or reaches the boundary of one of them; where it reaches a boundary, an edge of that
//! face passes through the inside of the other. The test finds those edges: for each edge of a
//! face bounding a solid region and each such face its box meets and that does not hold it, the
//! edge's curve is intersected with the face, and a point inside the face (classified on the face,
//! not on its edges or vertices), away from the edge's ends, where the curve crosses the surface
//! at more than [`MIN_CROSSING_ANGLE_DEG`], is a crossing. A crossing curve that closes inside
//! both faces without reaching an edge is not found. [`first_crossing_of_any_face`] is the same test
//! of a sheet's faces, which bound no solid region.
//!
//! An edge never meets the faces that hold it, so faces that share an edge are not paired over
//! it, and touching is never a crossing: an edge end on a face (a pinch or a T-junction), an edge
//! tangent to a face or lying in it, a solve or classification that fails. Settled without a
//! curve/surface solve where that is exact: a planar face and an edge whose box lies wholly on one
//! side of its plane; a straight edge and a planar face (their one point in closed form); an edge
//! whose box lies farther from a cone or cylinder face's surface than its own size (a closed-form
//! distance bound); an edge whose box misses the face's box narrowed to what the face holds
//! ([`crate::query::face::p1::proved_bounding_box`]: a curved face's loose box is its surface's
//! whole control net).
//!
//! [`faces_run_into`] is the test for an edit that moved some faces of a sound body: those faces
//! alone, each against the faces it shares no edge with, by the intersection of the two faces.
//! That finds a crossing curve that closes inside both too, and a face that lies on another.
//!
//! [`faces_through_others`] asks the same of a few faces, sheets included: it intersects them with
//! the rest of the body face by face, so it also finds a crossing that no edge runs through.
//!
//! [`first_self_crossing`] also looks within each face for a transverse intersection of two
//! different parts of its surface, keeping both parameter points inside the face's trims.

use std::cell::Cell;

use crate::curve::curve::Curve;
use crate::error::intersect::IntersectFailure;
use crate::error::{EntityRef, Result};
use crate::geom::extent3d::Extent3d;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::knots::Side;
use crate::query::face::p1::{point_3d_classify_at, Point3dClassifyOptions};
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p7::drop_points_to_tangent_plane;
use crate::topology::brep::validation::spatial::SpatialIndex;
use crate::topology::face::p2 as fp2;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge as tedge, Brep, EdgeId, FaceId};

const OP: &str = "topology::brep::validation::crossing";

/// The angle between an edge's tangent and a face's tangent plane below which the edge is taken
/// as touching the face, not crossing it.
pub const MIN_CROSSING_ANGLE_DEG: f64 = 2.0;

/// The sine of [`MIN_CROSSING_ANGLE_DEG`].
pub(super) fn min_crossing_sin() -> f64 {
    crate::math::det::sin(MIN_CROSSING_ANGLE_DEG.to_radians())
}

/// One half of a UV trim leaving a loop contact. The two halves of a visit
/// can belong to different edge uses at a vertex.
#[derive(Clone, Copy)]
pub(in crate::topology) struct TrimBranch<'a> {
    curve: &'a Curve,
    at: f64,
    forward: bool,
    pub(in crate::topology) tangent: Vec3,
}

impl<'a> TrimBranch<'a> {
    pub(in crate::topology) fn new(
        k: &Kernel,
        curve: &'a Curve,
        at: f64,
        forward: bool,
    ) -> Result<Option<Self>> {
        // Side::Left (true) starts the span here, Side::Right ends it.
        let eval = curve.evaluate(k, at, 1, forward, false)?;
        Ok(eval.get(1).and_then(|v| v.unitize().ok()).map(|v| Self {
            curve,
            at,
            forward,
            tangent: if forward { v } else { -v },
        }))
    }
}

/// At a shallow contact a small error along the curves can make even a
/// double root look transverse. Compare the actual trims on each side.
/// Return None for corners and transverse contacts, where the one-sided
/// tangent rays already give the cyclic order.
pub(in crate::topology) fn shallow_crossing(
    k: &Kernel,
    [a, b]: [TrimBranch<'_>; 2],
    [mut c, mut d]: [TrimBranch<'_>; 2],
    tol: f64,
) -> Result<Option<bool>> {
    let smooth = |u: Vec3, v: Vec3| (u + v).length() <= crate::math::EFF_ZERO_SQRT;
    if !smooth(a.tangent, b.tangent)
        || !smooth(c.tangent, d.tangent)
        || a.tangent.cross(c.tangent).z.abs() > min_crossing_sin()
    {
        return Ok(None);
    }
    if a.tangent.dot(c.tangent) < 0.0 {
        std::mem::swap(&mut c, &mut d);
    }
    // Both comparisons look outwards. The reference direction reverses
    // between them, so equal nonzero signs mean the trims exchanged sides.
    // If either side cannot separate before ending, leave the decision to
    // the one-sided tangent test.
    let (Some(left), Some(right)) = (departure_side(k, a, c, tol)?, departure_side(k, b, d, tol)?)
    else {
        return Ok(None);
    };
    Ok(Some(left == right))
}

/// Take equal chord lengths, independent of parameter speed. Use the first
/// separation outside the intersection tolerance on this side. If a branch
/// ends before the next step, test once more at the nearer end before
/// giving up.
fn departure_side(
    k: &Kernel,
    a: TrimBranch<'_>,
    b: TrimBranch<'_>,
    tol: f64,
) -> Result<Option<bool>> {
    use crate::curve::curve::p2::euclidian_step_off;
    let p = a.curve.evaluate_point(k, a.at)?;
    let q = b.curve.evaluate_point(k, b.at)?;
    let step = |branch: TrimBranch<'_>, r: f64| -> Result<Option<Point3>> {
        let span = branch.curve.natural_interval();
        let found = euclidian_step_off(
            k,
            branch.curve,
            &span,
            branch.at,
            branch.forward,
            r,
            crate::math::EFF_ZERO_SQRT,
        )?;
        if !found.converged {
            return Ok(None);
        }
        Ok(Some(branch.curve.evaluate_point(k, found.end_param)?))
    };
    let end_point = |branch: TrimBranch<'_>| -> Result<Point3> {
        let span = branch.curve.natural_interval();
        let end_t = if branch.forward {
            span.max()
        } else {
            span.min()
        };
        branch.curve.evaluate_point(k, end_t)
    };
    let judge = |x: Point3, y: Point3| -> Option<Option<bool>> {
        let axis = (x - p) + (y - q);
        if axis.dot(a.tangent) <= 0.0 || axis.dot(b.tangent) <= 0.0 {
            return None;
        }
        let side = axis.cross(y - x).z;
        if side.abs() > tol * axis.length() {
            return Some(Some(side > 0.0));
        }
        Some(None)
    };
    let mut prev_radius = 0.0;
    let mut radius = 2.0 * tol.max(crate::math::EFF_ZERO);
    // Cover up to 2^32 tolerance lengths, with bounded work for overlaps.
    for _ in 0..32 {
        let (Some(x), Some(y)) = (step(a, radius)?, step(b, radius)?) else {
            let ea = end_point(a)?;
            let eb = end_point(b)?;
            let (da, db) = (ea.distance(p), eb.distance(q));
            let near = da.min(db);
            if near > prev_radius && near < radius {
                let x = if da <= db { Some(ea) } else { step(a, near)? };
                let y = if db <= da { Some(eb) } else { step(b, near)? };
                if let (Some(x), Some(y)) = (x, y) {
                    if let Some(Some(side)) = judge(x, y) {
                        return Ok(Some(side));
                    }
                }
            }
            break;
        };
        match judge(x, y) {
            None => break,
            Some(Some(side)) => return Ok(Some(side)),
            Some(None) => {}
        }
        prev_radius = radius;
        radius *= 2.0;
    }
    Ok(None)
}

/// A crossing found: an edge that runs through the inside of a face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crossing {
    /// The edge.
    pub edge: EdgeId,
    /// The face it runs through.
    pub face: FaceId,
    /// A point where it does.
    pub at: Point3,
}

/// What the test reads of one face: its box, its plane (a planar face), its edges (sorted) and
/// its box narrowed to what it holds, made at its first need.
struct FaceFacts {
    face: FaceId,
    bbox: Option<Extent3d>,
    plane: Option<(Point3, Vec3)>,
    edges: Vec<EdgeId>,
    /// Whether `proved` has been made.
    proved_made: Cell<bool>,
    proved: Cell<Option<Extent3d>>,
}

/// What the test reads of one edge: its box, its ends and whether it is straight.
struct EdgeFacts {
    bbox: Option<Extent3d>,
    ends: (Point3, Point3),
    straight: bool,
}

/// The faces of `b` that bound a solid: a side's region is not the infinite region.
fn solid_faces(b: &Brep) -> Result<Vec<FaceId>> {
    let infinite = b.infinite_region();
    let mut out = Vec::new();
    for &f in b.face_list() {
        let sides = fp2::face_side_regions(b, f)?;
        if sides.iter().any(|r| r.is_some() && *r != infinite) {
            out.push(f);
        }
    }
    Ok(out)
}

/// The plane of face `f`'s surface when it is a plane: a point on it and its unit normal.
pub(crate) fn face_plane(b: &Brep, f: FaceId) -> Result<Option<(Point3, Vec3)>> {
    let Some(surface) = fp2::surface(b, f)? else {
        return Ok(None);
    };
    let SurfaceKind::Plane(p) = surface.kind() else {
        return Ok(None);
    };
    let (point, normal, _) = p.is_planar();
    let len = normal.length();
    Ok((len > 0.0 && len.is_finite()).then(|| (point, normal / len)))
}

/// Edge `e`'s box grown by its tolerance; `None` when it cannot be computed.
fn edge_box(k: &Kernel, b: &Brep, e: EdgeId) -> Option<Extent3d> {
    let request = crate::nurbs::b_spline_curve::p2::BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let mut x = crate::query::edge::calculate_bounding_box(k, b, e, request, false)
        .ok()?
        .normal
        .filter(|x| !x.has_negative_volume())?;
    x.expand_absolute(tedge::tolerance(b, e).ok()?);
    Some(x)
}

/// The facts of edge `e`; `None` for an edge without curve.
fn edge_facts(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<EdgeFacts>> {
    let Some(curve) = tedge::curve(b, e)? else {
        return Ok(None);
    };
    let ivl = tedge::interval(b, e)?;
    let start = curve.evaluate(k, ivl.min(), 0, false, false)?;
    let end = curve.evaluate(k, ivl.max(), 0, false, false)?;
    let (Some(&p), Some(&q)) = (start.first(), end.first()) else {
        return Ok(None);
    };
    Ok(Some(EdgeFacts {
        bbox: edge_box(k, b, e),
        ends: (p, q),
        straight: matches!(curve.kind(), crate::curve::curve::CurveKind::Line(_)),
    }))
}

/// A box holding every point of face `f`, or `None` (no bound, every edge is near it) when none
/// can be made: [`crate::query::face::p1::calculate_bounding_box`]'s loose box, and for a face
/// linear in one direction the surface's own box too
/// ([`crate::query::face::p1::linear_face_surface_box`]), as such a face can bulge between interior
/// knots: an edge through the bulge is near.
///
/// # Errors
///
/// A cancellation.
pub(crate) fn face_box(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Extent3d>> {
    let loose = match crate::query::face::p1::calculate_bounding_box(k, b, f, false) {
        Ok(x) if !x.has_negative_volume() => x,
        Err(e) if e.is_cancelled() => return Err(e),
        _ => return Ok(None),
    };
    match crate::query::face::p1::linear_face_surface_box(k, b, f) {
        Ok(None) => Ok(Some(loose)),
        Ok(Some(surface)) => Ok(Some(loose.union(&surface))),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The first edge of `b` that runs through the inside of one of its faces (module docs), or
/// `None`. Nothing is written on `b`: the solves and classifications, which make faces' missing
/// UV trims and caches, run on a copy of it.
///
/// # Errors
///
/// A cancellation; those of reading the topology and of copying the body. A curve/surface solve
/// or a classification that fails is no crossing.
pub fn first_crossing(k: &Kernel, b: &Brep) -> Result<Option<Crossing>> {
    crossing_among(k, b, &solid_faces(b)?)
}

/// [`first_crossing`] of every face of `b`, those of a sheet too, which bound no solid and which
/// [`first_crossing`] leaves out: whether a sheet passes through itself.
///
/// # Errors
///
/// As [`first_crossing`].
pub fn first_crossing_of_any_face(k: &Kernel, b: &Brep) -> Result<Option<Crossing>> {
    crossing_among(k, b, b.face_list())
}

/// The first edge of one of `faces` that runs through the inside of another of them.
fn crossing_among(k: &Kernel, b: &Brep, faces: &[FaceId]) -> Result<Option<Crossing>> {
    if faces.len() < 2 {
        return Ok(None);
    }
    let mut facts: Vec<FaceFacts> = Vec::new();
    let mut edges: Vec<EdgeId> = Vec::new();
    for &f in faces {
        k.check_cancelled(OP)?;
        let bbox = face_box(k, b, f)?;
        let mut own = face_edges(b, f)?;
        own.sort_unstable();
        own.dedup();
        edges.extend(own.iter().copied());
        facts.push(FaceFacts {
            face: f,
            bbox,
            plane: face_plane(b, f)?,
            edges: own,
            proved_made: Cell::new(false),
            proved: Cell::new(None),
        });
    }
    edges.sort_unstable();
    edges.dedup();
    let index = SpatialIndex::new(facts.iter().map(|x| x.bbox));
    let mut copy: Option<Brep> = None;
    let mut scratch: Option<Brep> = None;
    for e in edges {
        k.check_cancelled(OP)?;
        let Some(ef) = edge_facts(k, b, e)? else {
            continue;
        };
        let near = match &ef.bbox {
            Some(x) => index.boxes_in_box(x, 0.0),
            None => (0..facts.len()).collect(),
        };
        for i in near {
            let Some(ff) = facts.get(i) else { continue };
            if ff.edges.binary_search(&e).is_ok() {
                continue;
            }
            let reach = 4.0 * fp2::tolerance(b, ff.face)?.max(tedge::tolerance(b, e)?);
            let candidates = match settle(&ef, ff, reach) {
                Settled::Apart => continue,
                Settled::At(p) => vec![p],
                Settled::Solve => {
                    if ef
                        .bbox
                        .as_ref()
                        .is_some_and(|x| off_cone(b, ff.face, x, reach))
                    {
                        continue;
                    }
                    if let (Some(x), Some(proved)) = (&ef.bbox, proved_box(k, b, ff, &mut scratch)?)
                    {
                        if x.are_disjoint(&proved, 0.0) {
                            continue;
                        }
                    }
                    let copy = match &mut copy {
                        Some(c) => c,
                        None => copy.insert(b.clone_for_trial_keeping_definitions()?),
                    };
                    match solve(k, copy, e, ff.face) {
                        Ok(points) => points,
                        Err(err) if err.is_cancelled() => return Err(err),
                        Err(_) => continue,
                    }
                }
            };
            for p in candidates {
                if (p - ef.ends.0).length() <= reach || (p - ef.ends.1).length() <= reach {
                    continue;
                }
                let copy = match &mut copy {
                    Some(c) => c,
                    None => copy.insert(b.clone_for_trial_keeping_definitions()?),
                };
                match crosses_at(k, copy, e, ff.face, p) {
                    Ok(true) => {
                        return Ok(Some(Crossing {
                            edge: e,
                            face: ff.face,
                            at: p,
                        }))
                    }
                    Err(err) if err.is_cancelled() => return Err(err),
                    Ok(false) | Err(_) => {}
                }
            }
        }
    }
    Ok(None)
}

/// What [`settle`] decides of an edge and a face without a curve/surface solve.
enum Settled {
    /// They do not meet.
    Apart,
    /// They can meet only at this point.
    At(Point3),
    /// A solve decides.
    Solve,
}

/// An edge and a face settled without a solve where that is exact: a planar face and an edge
/// whose box lies wholly on one side of its plane (apart); a straight edge and a planar face
/// (parallel: apart or lying in it, which is no crossing; else their one point, apart when it
/// is off the edge).
fn settle(ef: &EdgeFacts, ff: &FaceFacts, reach: f64) -> Settled {
    let Some((at, n)) = ff.plane else {
        return Settled::Solve;
    };
    if let Some(x) = &ef.bbox {
        let side: Vec<f64> = x.corners().iter().map(|&c| (c - at).dot(n)).collect();
        if side.iter().all(|&d| d > reach) || side.iter().all(|&d| d < -reach) {
            return Settled::Apart;
        }
    }
    if !ef.straight {
        return Settled::Solve;
    }
    let (p, q) = ef.ends;
    let (dp, dq) = ((p - at).dot(n), (q - at).dot(n));
    let len = (q - p).length();
    if len <= 0.0 || (dq - dp).abs() <= len * min_crossing_sin() {
        return Settled::Apart;
    }
    let s = dp / (dp - dq);
    if !(0.0..=1.0).contains(&s) {
        return Settled::Apart;
    }
    Settled::At(p + (q - p) * s)
}

/// Whether box `x` lies farther than `reach` from every point of face `f`'s surface when it is
/// a cone or cylinder: the closed-form lower bound of the distance from the box's centre
/// (`Cone::distance_lower_bound`) past half the box's diagonal.
fn off_cone(b: &Brep, f: FaceId, x: &Extent3d, reach: f64) -> bool {
    let Ok(Some(surface)) = fp2::surface(b, f) else {
        return false;
    };
    let SurfaceKind::Cone(cone) = surface.kind() else {
        return false;
    };
    let corners = x.corners();
    let (Some(&lo), Some(&hi)) = (corners.first(), corners.last()) else {
        return false;
    };
    let (centre, half) = ((lo + hi) * 0.5, (hi - lo).length() * 0.5);
    cone.distance_lower_bound(centre)
        .is_some_and(|d| d > half + reach)
}

/// Face `ff`'s box narrowed to what it holds ([`crate::query::face::p1::proved_bounding_box`]),
/// made once.
fn proved_box(
    k: &Kernel,
    b: &Brep,
    ff: &FaceFacts,
    scratch: &mut Option<Brep>,
) -> Result<Option<Extent3d>> {
    if ff.proved_made.get() {
        return Ok(ff.proved.get());
    }
    let proved = crate::query::face::p1::proved_bounding_box(k, b, ff.face, scratch)?;
    ff.proved.set(proved);
    ff.proved_made.set(true);
    Ok(proved)
}

/// The points where edge `e`'s curve meets face `f`'s surface over the face's domain (the face's
/// hits inside or on its boundary); overlaps (the curve lying in the surface) are touching, not
/// crossing, and left out.
fn solve(k: &Kernel, b: &mut Brep, e: EdgeId, f: FaceId) -> Result<Vec<Point3>> {
    let Some(curve) = tedge::curve(b, e)? else {
        return Ok(Vec::new());
    };
    let mut curve = curve.clone();
    let mut ivl = tedge::interval(b, e)?;
    curve.trim(
        k,
        &mut ivl,
        crate::nurbs::b_spline_curve_n_lib::TrimMode::Notify,
    )?;
    let tol = fp2::tolerance(b, f)?.max(tedge::tolerance(b, e)?);
    match crate::intersect::api_intersectors::intersect_curve_face_within(k, &curve, b, f, tol) {
        Ok(hits) => Ok(hits.points),
        Err(err)
            if matches!(
                err.intersect_failure(),
                Some(IntersectFailure::NoIntersection)
            ) =>
        {
            Ok(Vec::new())
        }
        Err(err) => Err(err),
    }
}

/// Whether edge `e` crosses face `f` at `at`: the point classifies inside the face (not on its
/// edges or vertices), and the edge's tangent there leaves the face's tangent plane at more than
/// [`MIN_CROSSING_ANGLE_DEG`].
fn crosses_at(k: &Kernel, b: &mut Brep, e: EdgeId, f: FaceId, at: Point3) -> Result<bool> {
    let tol = tedge::tolerance(b, e)?;
    let mut pc = PointClassification::<EntityRef>::new(tol);
    let uv = point_3d_classify_at(
        k,
        b,
        f,
        at,
        tol,
        true,
        &mut pc,
        Point3dClassifyOptions::default(),
    )?;
    let Some(uv) = uv else { return Ok(false) };
    if pc.point_class() != PointClassType::Face {
        return Ok(false);
    }
    let Some(surface) = fp2::surface(b, f)? else {
        return Ok(false);
    };
    let n = surface.evaluate_normal(k, uv, Side::Left, Side::Left)?;
    let Some(t) = crate::query::edge::closest_point(k, b, e, at)? else {
        return Ok(false);
    };
    let Some(curve) = tedge::curve(b, e)? else {
        return Ok(false);
    };
    let d = curve.evaluate(k, t.parameter, 1, false, false)?;
    let Some(&tangent) = d.get(1) else {
        return Ok(false);
    };
    let (nl, tl) = (n.length(), tangent.length());
    if !(nl > 0.0 && tl > 0.0 && nl.is_finite() && tl.is_finite()) {
        return Ok(false);
    }
    let sin = (n.dot(tangent) / (nl * tl)).abs();
    Ok(sin > min_crossing_sin())
}

/// Two faces of one body that run into each other: what [`faces_run_into`] found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FacesMeet {
    /// The face asked about.
    pub face: FaceId,
    /// The face it runs into.
    pub other: FaceId,
    /// A point inside both.
    pub at: Point3,
}

/// Where along a curve [`faces_run_into`] looks, as shares of its interval: no middle alone,
/// which can fall on an edge.
const LOOKS: [f64; 3] = [0.21, 0.47, 0.83];

/// The faces of `b` that one of `moved` runs into: those that share no edge with it and that it
/// crosses inside both, at more than [`MIN_CROSSING_ANGLE_DEG`], or lies on, or that end on an edge
/// inside it where the body runs on to its other side. Each pair is given once. Faces that only
/// touch, at a point or along a line, are no such pair, an edge on that line or not: a round hole
/// just under a plane, its seam the line, or a ridge that ends in it. Nothing is written on `b`.
///
/// # Errors
///
/// A cancellation; those of reading the topology and of copying the body. A pair whose
/// intersection fails is given only where an edge of one lies on the other.
pub fn faces_run_into(k: &Kernel, b: &Brep, moved: &[FaceId]) -> Result<Vec<FacesMeet>> {
    let faces = solid_faces(b)?;
    let mut boxes = Vec::new();
    let mut edges = Vec::new();
    for &f in &faces {
        k.check_cancelled(OP)?;
        boxes.push(face_box(k, b, f)?);
        let mut own = face_edges(b, f)?;
        own.sort_unstable();
        own.dedup();
        edges.push(own);
    }
    let index = SpatialIndex::new(boxes.iter().copied());
    let mut copy: Option<Brep> = None;
    let mut done: Vec<(FaceId, FaceId)> = Vec::new();
    let mut out = Vec::new();
    for &f in moved {
        let Some(i) = faces.iter().position(|&g| g == f) else {
            continue;
        };
        let (Some(bbox), Some(own)) = (boxes.get(i), edges.get(i)) else {
            continue;
        };
        let near = match bbox {
            Some(x) => index.boxes_in_box(x, fp2::tolerance(b, f)?),
            None => (0..faces.len()).collect(),
        };
        for j in near {
            let (Some(&g), Some(theirs)) = (faces.get(j), edges.get(j)) else {
                continue;
            };
            if g == f
                || done.contains(&(g, f))
                || theirs.iter().any(|e| own.binary_search(e).is_ok())
                || off_plane(b, f, boxes.get(j).and_then(Option::as_ref))?
                || off_plane(b, g, bbox.as_ref())?
            {
                continue;
            }
            k.check_cancelled(OP)?;
            done.push((f, g));
            let copy = match &mut copy {
                Some(c) => c,
                None => copy.insert(b.clone_for_trial_keeping_definitions()?),
            };
            if let Some(at) = meeting_point(k, copy, (f, own), (g, theirs))? {
                out.push(FacesMeet {
                    face: f,
                    other: g,
                    at,
                });
            }
        }
    }
    Ok(out)
}

/// Whether box `x` lies wholly to one side of planar face `f`'s plane, out of its reach; `false`
/// for a face on any other surface.
fn off_plane(b: &Brep, f: FaceId, x: Option<&Extent3d>) -> Result<bool> {
    let (Some(x), Some((at, n))) = (x, face_plane(b, f)?) else {
        return Ok(false);
    };
    let reach = 4.0 * fp2::tolerance(b, f)?;
    let side = x.corners().map(|c| (c - at).dot(n));
    Ok(side.iter().all(|&d| d > reach) || side.iter().all(|&d| d < -reach))
}

/// A point inside both faces where they cross, or where an edge of one runs inside the other.
fn meeting_point(
    k: &Kernel,
    b: &mut Brep,
    (f, f_edges): (FaceId, &[EdgeId]),
    (g, g_edges): (FaceId, &[EdgeId]),
) -> Result<Option<Point3>> {
    for (edges, face) in [(g_edges, f), (f_edges, g)] {
        for &e in edges {
            if let Some(at) = lies_inside(k, b, e, face)? {
                if passes_at(k, b, e, face, at)? {
                    return Ok(Some(at));
                }
            }
        }
    }
    let met = crate::intersect::api_intersectors::intersect_faces(
        k,
        crate::intersect::api_intersectors::FaceBodies::One(b),
        f,
        g,
        false,
    );
    let curves = match met {
        Ok(met) => met.curves,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    for curve in &curves {
        let at = crossing_on(
            k,
            b,
            (f, g),
            curve,
            LOOKS,
            min_crossing_sin(),
            own_normal_inside,
        )?;
        if at.is_some() {
            return Ok(at);
        }
    }
    Ok(None)
}

/// The middle of edge `e` where the edge runs inside face `f`: at each of [`LOOKS`] it is on the
/// face, off its edges.
fn lies_inside(k: &Kernel, b: &mut Brep, e: EdgeId, f: FaceId) -> Result<Option<Point3>> {
    let Some(curve) = tedge::curve(b, e)?.cloned() else {
        return Ok(None);
    };
    let ivl = tedge::interval(b, e)?;
    let mut middle = None;
    for share in LOOKS {
        let d = curve.evaluate(k, ivl.min() + share * ivl.length(), 0, false, false)?;
        let Some(&at) = d.first() else {
            return Ok(None);
        };
        if own_normal_inside(k, b, f, at)?.is_none() {
            return Ok(None);
        }
        middle = Some(at);
    }
    Ok(middle)
}

/// Whether the faces of edge `e`, whose point `at` is inside face `f`, do more there than touch
/// `f`: one of them lies on it beside the edge, or they leave it to both of its sides. A flat face
/// halved along the line where a round hole touches it stays level with the hole there, to neither.
fn passes_at(k: &Kernel, b: &mut Brep, e: EdgeId, f: FaceId, at: Point3) -> Result<bool> {
    let Some(n) = own_normal_inside(k, b, f, at)? else {
        return Ok(false);
    };
    let reach = fp2::tolerance(b, f)?.max(tedge::tolerance(b, e)?);
    let (mut above, mut below) = (false, false);
    for h in tedge::faces(b, e, None)? {
        for q in points_beside(k, b, e, h, at)? {
            if own_normal_inside(k, b, f, q)?.is_some() {
                return Ok(true);
            }
            let height = (q - at).dot(n);
            above |= height > reach;
            below |= height < -reach;
        }
    }
    Ok(above && below)
}

/// A point of face `h` to each side of its edge `e` at `at`, square to the edge, where the face is
/// there: a fiftieth of the face's size away, or half that and so on where it is narrower. A round
/// face has left its tangent plane by then, which it has not a hair from the edge.
fn points_beside(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    h: FaceId,
    at: Point3,
) -> Result<Vec<Point3>> {
    let mut out = Vec::new();
    let tol = fp2::tolerance(b, h)?;
    let mut pc = PointClassification::<EntityRef>::new(tol);
    let options = Point3dClassifyOptions::default();
    let uv = match point_3d_classify_at(k, b, h, at, tol, true, &mut pc, options) {
        Ok(Some(uv)) => uv,
        Err(e) if e.is_cancelled() => return Err(e),
        Ok(None) | Err(_) => return Ok(out),
    };
    let (Some(surface), Some(size), Some(along)) = (
        fp2::surface(b, h)?.cloned(),
        face_box(k, b, h)?.map(|x| x.size().length()),
        tangent_at(k, b, e, at)?,
    ) else {
        return Ok(out);
    };
    let normal = match surface.evaluate_normal(k, uv, Side::Left, Side::Left) {
        Ok(n) => n,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(out),
    };
    let across = normal.cross(along);
    let len = across.length();
    if !(len > 0.0 && len.is_finite()) {
        return Ok(out);
    }
    for side in [across / len, -across / len] {
        let mut step = size / 50.0;
        while step > 10.0 * tol {
            let near = drop_points_to_tangent_plane(
                k,
                &surface,
                uv,
                Side::Left,
                Side::Left,
                &[at + side * step],
            )
            .and_then(|uvs| match uvs.first() {
                Some(&uv) => surface.evaluate_point(k, uv).map(Some),
                None => Ok(None),
            });
            match near {
                Ok(Some(q)) if own_normal_inside(k, b, h, q)?.is_some() => {
                    out.push(q);
                    break;
                }
                Err(e) if e.is_cancelled() => return Err(e),
                Ok(_) | Err(_) => step *= 0.5,
            }
        }
    }
    Ok(out)
}

/// Edge `e`'s direction at its point `at`, of any length.
fn tangent_at(k: &Kernel, b: &Brep, e: EdgeId, at: Point3) -> Result<Option<Vec3>> {
    let (Some(t), Some(curve)) = (
        crate::query::edge::closest_point(k, b, e, at)?,
        tedge::curve(b, e)?,
    ) else {
        return Ok(None);
    };
    let d = curve.evaluate(k, t.parameter, 1, false, false)?;
    Ok(d.get(1).copied())
}

/// [`normal_inside`] within the face's own tolerance; `None` where it cannot be told.
fn own_normal_inside(k: &Kernel, b: &mut Brep, f: FaceId, at: Point3) -> Result<Option<Vec3>> {
    let tol = fp2::tolerance(b, f)?;
    match normal_inside(k, b, f, at, tol) {
        Err(e) if !e.is_cancelled() => Ok(None),
        normal => normal,
    }
}

/// A face that passes through another face of its body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceCrossing {
    /// The face asked about.
    pub face: FaceId,
    /// The face it passes through.
    pub through: FaceId,
    /// A point of the curve in which they cross, inside both.
    pub at: Point3,
}

/// What [`faces_through_others`] finds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FacesThrough {
    /// Where the faces cross others: one for each curve in which two of them do.
    pub crossings: Vec<FaceCrossing>,
    /// The pairs of faces whose intersection could not be computed: nothing is known of them.
    pub unread: Vec<(FaceId, FaceId)>,
}

/// Where along a curve in which two faces meet they are tested for crossing, as fractions of its
/// interval.
const CURVE_POINTS: [f64; 3] = [0.5, 0.21, 0.83];

/// Where each of `faces` passes through another face of `b`, sheets included: the two are
/// intersected as faces ([`crate::intersect::api_intersectors::intersect_faces`]), and a curve in
/// which they meet is a crossing where a point of it lies inside both faces, not on an edge or
/// vertex of either, with their tangent planes more than [`MIN_CROSSING_ANGLE_DEG`] apart. So
/// faces that share an edge, touch, lie on one another, or end on one another do not cross.
/// Unlike [`first_crossing`] this needs no edge that runs through the inside of a face (two walls
/// of one height crossed over their whole height have none), and it costs a surface/surface solve
/// for each pair not settled without one: faces whose boxes miss each other, and a planar face
/// and one whose box stays on one side of its plane. Nothing is written on `b`.
///
/// # Errors
///
/// A cancellation; those of reading the topology and of copying the body; a face not of `b`.
pub fn faces_through_others(k: &Kernel, b: &Brep, faces: &[FaceId]) -> Result<FacesThrough> {
    faces_through_others_at_sine(k, b, faces, min_crossing_sin())
}

/// A transverse crossing of a finished loft, including a wall through its own cap or itself.
/// Unlike the diagnostic query's two-degree threshold, any turn above the kernel's angular
/// zero counts: a strength just above the cap-crossing limit must not get a two-degree grace.
/// This searches for witnesses on the exact trimmed surfaces, never on a mesh or cutting grid.
/// No witness is not a certificate of disjointness; unread intersections remain undecided.
///
/// A wall that comes through its cap on one side only crosses it in an arc that begins and ends
/// on the edge the two share, where intersecting the faces need not give the arc apart from that
/// edge. So each curved wall is also asked line by line where it meets a flat cap
/// ([`wall_through_cap`]).
///
/// # Errors
///
/// Cancellation, topology or copying failures, as in [`faces_through_others`].
pub fn first_loft_crossing(k: &Kernel, b: &Brep) -> Result<Option<FaceCrossing>> {
    let found = faces_through_others_at_sine(k, b, b.face_list(), crate::math::EFF_ZERO_RAD)?;
    if let Some(crossing) = found.crossings.into_iter().next() {
        return Ok(Some(crossing));
    }
    if let Some(crossing) = first_wall_through_cap(k, b, crate::math::EFF_ZERO_RAD)? {
        return Ok(Some(crossing));
    }
    first_self_crossing(k, b, b.face_list())
}

/// The first point at which a curved face of `b` passes through a planar one, by
/// [`wall_through_cap`] for each pair whose boxes do not settle it.
fn first_wall_through_cap(k: &Kernel, b: &Brep, minimum_sine: f64) -> Result<Option<FaceCrossing>> {
    let (mut caps, mut walls) = (Vec::new(), Vec::new());
    for &f in b.face_list() {
        let bbox = face_box(k, b, f)?;
        match face_plane(b, f)? {
            Some(plane) => caps.push((f, bbox, plane)),
            None => walls.push((f, bbox)),
        }
    }
    let mut copy: Option<Brep> = None;
    for (wall, wall_box) in &walls {
        for (cap, cap_box, plane) in &caps {
            let reach = 4.0 * fp2::tolerance(b, *wall)?.max(fp2::tolerance(b, *cap)?);
            if let (Some(x), Some(y)) = (wall_box, cap_box) {
                if x.are_disjoint(y, reach) || on_one_side(Some(plane), x, reach) {
                    continue;
                }
            }
            let copy = match &mut copy {
                Some(c) => c,
                None => copy.insert(b.clone_for_trial_keeping_definitions()?),
            };
            if let Some(at) = wall_through_cap(k, copy, *wall, (*cap, *plane), minimum_sine)? {
                return Ok(Some(FaceCrossing {
                    face: *wall,
                    through: *cap,
                    at,
                }));
            }
        }
    }
    Ok(None)
}

/// The steps the lines of [`wall_through_cap`] divide a wall into.
const WALL_LINES: u32 = 32;

/// A point where face `wall` passes through the planar face `cap`, inside both: the wall's own
/// parameter lines, exact curves on it, are intersected with the cap, evenly spaced both ways
/// and then closer about the line that reaches farthest to each side of the cap's plane. Two
/// faces that share an edge meet along it as well, and a line crosses that edge at its end,
/// apart from where it comes through the cap.
fn wall_through_cap(
    k: &Kernel,
    b: &mut Brep,
    wall: FaceId,
    (cap, plane): (FaceId, (Point3, Vec3)),
    minimum_sine: f64,
) -> Result<Option<Point3>> {
    use crate::nurbs::b_spline_surface::SurfParamType;
    let domain = fp2::uv_domain(b, wall)?;
    for way in [SurfParamType::U, SurfParamType::V] {
        let across = match way {
            SurfParamType::U => domain.u_interval(),
            _ => domain.v_interval(),
        };
        let step = across.length() / f64::from(WALL_LINES);
        let mut farthest = [(across.min(), 0.0_f64); 2];
        for i in 0..=WALL_LINES {
            let line = across.min() + step * f64::from(i);
            let (at, reach) = line_through_cap(k, b, wall, (cap, plane), way, line, minimum_sine)?;
            if at.is_some() {
                return Ok(at);
            }
            for (best, reach) in farthest.iter_mut().zip(reach) {
                if i == 0 || reach > best.1 {
                    *best = (line, reach);
                }
            }
        }
        for (near, _) in farthest {
            for i in 1..2 * WALL_LINES {
                let line = near + step * (f64::from(i) / f64::from(WALL_LINES) - 1.0);
                if i == WALL_LINES || line <= across.min() || line >= across.max() {
                    continue;
                }
                let (at, _) = line_through_cap(k, b, wall, (cap, plane), way, line, minimum_sine)?;
                if at.is_some() {
                    return Ok(at);
                }
            }
        }
    }
    Ok(None)
}

/// Where the line of face `wall` at the fixed parameter `line` (of `way`) passes through the
/// planar face `cap`, inside both, and how far it reaches to each side of the cap's plane at a
/// few points between its ends. The reach only says where to look closer; it decides nothing.
/// A line that cannot be read gives no point.
fn line_through_cap(
    k: &Kernel,
    b: &mut Brep,
    wall: FaceId,
    (cap, (origin, normal)): (FaceId, (Point3, Vec3)),
    way: crate::nurbs::b_spline_surface::SurfParamType,
    line: f64,
    minimum_sine: f64,
) -> Result<(Option<Point3>, [f64; 2])> {
    const PARTS: u32 = 9;
    k.check_cancelled(OP)?;
    let mut reach = [f64::NEG_INFINITY; 2];
    let tol = fp2::tolerance(b, wall)?.max(fp2::tolerance(b, cap)?);
    let domain = fp2::uv_domain(b, wall)?;
    let made = match fp2::surface(b, wall)? {
        Some(s) => s.create_iso_parametric_curve(k, way, line, 0.0, Some(&domain), false),
        None => return Ok((None, reach)),
    };
    let curve = match made {
        Ok(made) => made.curve,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok((None, reach)),
    };
    let along = curve.natural_interval();
    for i in 1..PARTS {
        let t = along.min() + along.length() * f64::from(i) / f64::from(PARTS);
        if let Some(&p) = curve.evaluate(k, t, 0, false, false)?.first() {
            let height = (p - origin).dot(normal);
            reach = [reach[0].max(height), reach[1].max(-height)];
        }
    }
    // A line in the cap's plane (its own rim, or a section level with it) touches the cap.
    if reach.iter().all(|r| *r <= tol) {
        return Ok((None, reach));
    }
    let hits = match crate::intersect::api_intersectors::intersect_curve_face_within(
        k, &curve, b, cap, tol,
    ) {
        Ok(hits) => hits.points,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok((None, reach)),
    };
    for at in hits {
        let (Some(n), Some(m)) = (
            own_normal_inside(k, b, cap, at)?,
            own_normal_inside(k, b, wall, at)?,
        ) else {
            continue;
        };
        if n.cross(m).length() > minimum_sine {
            return Ok((Some(at), reach));
        }
    }
    Ok((None, reach))
}

fn faces_through_others_at_sine(
    k: &Kernel,
    b: &Brep,
    faces: &[FaceId],
    minimum_sine: f64,
) -> Result<FacesThrough> {
    let mut out = FacesThrough::default();
    let mut all = Vec::new();
    for &f in b.face_list() {
        k.check_cancelled(OP)?;
        let reach = 4.0 * fp2::tolerance(b, f)?;
        all.push((f, face_box(k, b, f)?, face_plane(b, f)?, reach));
    }
    let mut copy: Option<Brep> = None;
    for (n, &f) in faces.iter().enumerate() {
        let tol = fp2::tolerance(b, f)?;
        let Some((_, own_box, own_plane, own_reach)) = all.iter().find(|x| x.0 == f) else {
            continue;
        };
        for (g, bbox, plane, reach) in &all {
            // A pair of two of the faces asked about is read once.
            if *g == f || faces.iter().take(n).any(|x| x == g) {
                continue;
            }
            k.check_cancelled(OP)?;
            let reach = reach.max(*own_reach);
            if let (Some(x), Some(y)) = (own_box, bbox) {
                if x.are_disjoint(y, reach)
                    || on_one_side(own_plane.as_ref(), y, reach)
                    || on_one_side(plane.as_ref(), x, reach)
                {
                    continue;
                }
            }
            let copy = match &mut copy {
                Some(c) => c,
                None => copy.insert(b.clone_for_trial_keeping_definitions()?),
            };
            let tol = tol.max(fp2::tolerance(b, *g)?);
            match pair_crossings(k, copy, [f, *g], tol, minimum_sine) {
                Ok(points) => out
                    .crossings
                    .extend(points.into_iter().map(|at| FaceCrossing {
                        face: f,
                        through: *g,
                        at,
                    })),
                Err(e) if e.is_cancelled() => return Err(e),
                Err(_) => out.unread.push((f, *g)),
            }
        }
    }
    Ok(out)
}

/// A transverse crossing within one of `faces`: two parameter points inside the same trimmed
/// face with the same position and different tangent planes. The returned crossing names that
/// face twice. Nothing is written on `b`.
///
/// This is a positive witness search, not a certificate that a face is free of intersections.
/// The surface intersector searches for crossing curves; its paired UV curves seed a local
/// root solve. Only a root inside both trims with transverse normals is reported. The trivial
/// equal-parameter solution, a closed surface's seam, and tangent contact are not crossings.
/// The absence of a witness, including an intersection curve whose tested points fall outside
/// the trims, establishes nothing about the untested parts of the face.
///
/// # Errors
///
/// Cancellation, topology or copying failures. A failed surface intersection, refinement or
/// trim classification gives no witness, never a crossing or a certificate of no crossing.
pub fn first_self_crossing(k: &Kernel, b: &Brep, faces: &[FaceId]) -> Result<Option<FaceCrossing>> {
    use crate::intersect::surface_intersector::p5::do_intersection;
    use crate::surface::surface::p2::TsectCurveType;

    let mut copy: Option<Brep> = None;
    for &f in faces {
        k.check_cancelled(OP)?;
        // A plane has a unique point at each pair of parameters and cannot cross itself.
        if face_plane(b, f)?.is_some() {
            continue;
        }
        let Some(surface) = fp2::surface(b, f)? else {
            continue;
        };
        let mut surface = surface.clone_for_evaluation_keeping_definition()?;
        // The copy is searched untrimmed, over the face's domain, so it belongs to no face: a
        // surface that names one needs that face's trims in the intersector, which stops without
        // them. `self_crossing_on` asks the face itself about each point.
        surface.set_owner(None);
        let domain = fp2::uv_domain(b, f)?;
        let tol = fp2::tolerance(b, f)?;
        // Both arguments must be the same surface object: pointer equality enables the
        // intersector's self-intersection mode, which removes the surface's own closure.
        let met = match do_intersection(
            k,
            &surface,
            &domain,
            &surface,
            &domain,
            [false, false],
            Some(tol),
            Some(MIN_CROSSING_ANGLE_DEG.to_radians()),
        ) {
            Ok(met) => met,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => continue,
        };
        for (i, curve) in met.curves_3d.iter().enumerate() {
            if !matches!(
                met.curve_types.get(i),
                Some(TsectCurveType::Crossing | TsectCurveType::NearTangent)
            ) {
                continue;
            }
            let (Some(a), Some(c)) = (
                met.surface1_uv_curves.get(i).and_then(Option::as_ref),
                met.surface2_uv_curves.get(i).and_then(Option::as_ref),
            ) else {
                continue;
            };
            let copy = match &mut copy {
                Some(c) => c,
                None => copy.insert(b.clone_for_trial_keeping_definitions()?),
            };
            match self_crossing_on(k, copy, f, &surface, &domain, [a, c], curve, tol) {
                Ok(Some(at)) => {
                    return Ok(Some(FaceCrossing {
                        face: f,
                        through: f,
                        at,
                    }))
                }
                Err(e) if e.is_cancelled() => return Err(e),
                Ok(None) | Err(_) => {}
            }
        }
    }
    Ok(None)
}

/// Refine the two UV preimages of an intersection curve and retain an interior transverse root.
fn self_crossing_on(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    surface: &crate::surface::surface::Surface,
    domain: &crate::geom::extent2d::Extent2d,
    uv_curves: [&Curve; 2],
    curve: &Curve,
    tol: f64,
) -> Result<Option<Point3>> {
    use crate::geom::vector2d::Point2;
    use crate::query::api_queries::face_classify_uv;
    use crate::surface::surface::p11::LocalSurfaceIntersectOptions;

    let interval = curve.natural_interval();
    for part in CURVE_POINTS {
        k.check_cancelled(OP)?;
        let t = interval.evaluate(part);
        let [a, c] = uv_curves;
        let (a, c) = (a.evaluate_point(k, t)?, c.evaluate_point(k, t)?);
        let Some(root) = surface.local_surface_intersect(
            k,
            domain,
            surface,
            domain,
            tol,
            Point2::new(a.x, a.y),
            Point2::new(c.x, c.y),
            &LocalSurfaceIntersectOptions::default(),
        )?
        else {
            continue;
        };
        if !(0.0..=tol).contains(&root.deviation)
            || !domain.contains_point(root.uv, 0.0)
            || !domain.contains_point(root.other_uv, 0.0)
            || face_classify_uv(k, b, f, root.uv)? != PointClassType::Face
            || face_classify_uv(k, b, f, root.other_uv)? != PointClassType::Face
        {
            continue;
        }
        let n = surface.evaluate_normal(k, root.uv, Side::Left, Side::Left)?;
        let m = surface.evaluate_normal(k, root.other_uv, Side::Left, Side::Left)?;
        let (nl, ml) = (n.length(), m.length());
        if nl > 0.0
            && ml > 0.0
            && nl.is_finite()
            && ml.is_finite()
            && (n / nl).cross(m / ml).length() > crate::math::EFF_ZERO_RAD
        {
            return surface.evaluate_point(k, root.uv).map(Some);
        }
    }
    Ok(None)
}

/// Whether box `x` stays on one side of `plane`, but for `reach`: what it holds may touch a face
/// in the plane, and does not pass through it.
fn on_one_side(plane: Option<&(Point3, Vec3)>, x: &Extent3d, reach: f64) -> bool {
    let Some(&(at, n)) = plane else { return false };
    let corners = x.corners();
    let mut side = corners.iter().map(|&c| (c - at).dot(n));
    side.clone().all(|d| d >= -reach) || side.all(|d| d <= reach)
}

/// A point of each curve in which faces `pair` of `b` cross.
fn pair_crossings(
    k: &Kernel,
    b: &mut Brep,
    pair: [FaceId; 2],
    tol: f64,
    minimum_sine: f64,
) -> Result<Vec<Point3>> {
    use crate::intersect::api_intersectors::{intersect_faces, FaceBodies};
    let [f, g] = pair;
    let curves = match intersect_faces(k, FaceBodies::One(b), f, g, false) {
        Ok(met) => met.curves,
        Err(e)
            if matches!(
                e.intersect_failure(),
                Some(IntersectFailure::NoIntersection)
            ) =>
        {
            return Ok(Vec::new())
        }
        Err(e) => return Err(e),
    };
    let mut points = Vec::new();
    for curve in &curves {
        points.extend(crossing_on(
            k,
            b,
            (f, g),
            curve,
            CURVE_POINTS,
            minimum_sine,
            |k, b, f, p| normal_inside(k, b, f, p, tol),
        )?);
    }
    Ok(points)
}

/// The first point at `parts` of `curve`, in which faces `f` and `g` of `b` meet, that `inside`
/// finds in both, their normals there crossing by more than `minimum_sine`: the faces cross
/// there. `inside` gives a face's unit normal at a point inside it.
fn crossing_on(
    k: &Kernel,
    b: &mut Brep,
    (f, g): (FaceId, FaceId),
    curve: &Curve,
    parts: [f64; 3],
    minimum_sine: f64,
    inside: impl Fn(&Kernel, &mut Brep, FaceId, Point3) -> Result<Option<Vec3>>,
) -> Result<Option<Point3>> {
    let along = curve.natural_interval();
    for part in parts {
        let t = along.min() + (along.max() - along.min()) * part;
        let Some(&p) = curve.evaluate(k, t, 0, false, false)?.first() else {
            continue;
        };
        let (Some(n), Some(m)) = (inside(k, b, f, p)?, inside(k, b, g, p)?) else {
            continue;
        };
        if n.cross(m).length() > minimum_sine {
            return Ok(Some(p));
        }
    }
    Ok(None)
}

/// The unit normal of face `f`'s surface at `at`, where that lies inside the face within `tol`,
/// not on its edges or vertices.
fn normal_inside(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    at: Point3,
    tol: f64,
) -> Result<Option<Vec3>> {
    let mut pc = PointClassification::<EntityRef>::new(tol);
    let options = Point3dClassifyOptions::default();
    let uv = point_3d_classify_at(k, b, f, at, tol, true, &mut pc, options)?;
    let (Some(uv), PointClassType::Face) = (uv, pc.point_class()) else {
        return Ok(None);
    };
    let Some(surface) = fp2::surface(b, f)? else {
        return Ok(None);
    };
    let n = surface.evaluate_normal(k, uv, Side::Left, Side::Left)?;
    let len = n.length();
    Ok((len > 0.0 && len.is_finite()).then(|| n / len))
}

#[cfg(test)]
mod tests {
    use super::{faces_run_into, faces_through_others, first_crossing, first_self_crossing};
    use crate::boolean::apart::finish_side_by_side_tail;
    use crate::boolean::merge::p3::combine_brep;
    use crate::kernel::Kernel;
    use crate::math::Vec3;
    use crate::primitive::api_primitives::create_box;

    /// The cubic ribbon (x, y, z) = (t^3 - t, t^2, 2v), -2 <= t <= 2 and
    /// 0 <= v <= 1, crosses itself on x = 0, y = 1 at the two interior parameters
    /// t = -1 and t = 1. Their tangents (2, -2) and (2, 2) are perpendicular.
    /// With t = 4u - 2 its exact cubic Bezier controls are
    /// (-6, 4), (26/3, -4/3), (-26/3, -4/3), (6, 4).
    #[test]
    fn a_face_crossing_itself_has_two_interior_parameter_points() {
        use crate::geom::extent2d::Extent2d;
        use crate::geom::tol::USE_DEFAULT;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        use crate::surface::surface::Surface;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p3::new_brep;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        use crate::topology::brep_cache::{arena_identity, CacheObject};
        use crate::topology::topology_traverser::Marks;

        let rows = [
            (-6.0, 4.0),
            (26.0 / 3.0, -4.0 / 3.0),
            (-26.0 / 3.0, -4.0 / 3.0),
            (6.0, 4.0),
        ]
        .into_iter()
        .map(|(x, y)| vec![CPoint::new(x, y, 0.0, 1.0), CPoint::new(x, y, 2.0, 1.0)])
        .collect();
        let net = NlSurface::new(
            rows,
            3,
            1,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(net, false));
        let mut k = Kernel::default();
        let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
        let mut state = ArenaNotifyState::new(&b);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        let keys = |f| arena_identity(CacheObject::Face(f));
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &keys,
        };
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let face =
            create_face_from_surface(&mut k, &mut b, Some(surface), &domain, &mut fenv).unwrap();
        let crossing = first_self_crossing(&k, &b, &[face])
            .unwrap()
            .expect("the two interior parts of the ribbon cross");
        assert_eq!((crossing.face, crossing.through), (face, face));
        assert!(crossing.at.x.abs() < 1e-6 && (crossing.at.y - 1.0).abs() < 1e-6);
        assert!(crossing.at.z > 0.0 && crossing.at.z < 2.0);

        let solid = create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
        assert_eq!(
            first_self_crossing(&k, &solid, solid.face_list()).unwrap(),
            None
        );
    }

    #[test]
    fn a_stopped_self_crossing_check_stays_stopped() {
        use crate::kernel::CancelToken;
        let mut k = Kernel::default();
        let b = create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let stop = CancelToken::new();
        stop.cancel();
        k.set_cancel_token(stop);
        assert!(first_self_crossing(&k, &b, b.face_list())
            .unwrap_err()
            .is_cancelled());
    }

    /// On y = x², a hit reported at x = 0.0001 misses the axis by only
    /// 1e-8 but reads exactly the same slope as the crossing line y = 0.0002x.
    #[test]
    fn shallow_crossing_distinguishes_a_smooth_touch_from_a_side_change() {
        use super::{shallow_crossing, TrimBranch};
        use crate::curve::curve::Curve;
        use crate::nurbs::b_spline_curve::BSplineCurveForm;
        use crate::primitive::api_curves::{create_canonical_curve, CanonicalCurveParams};

        let k = Kernel::default();
        let graph = |a, b, c| {
            Curve::from(
                create_canonical_curve(&CanonicalCurveParams {
                    points: &[
                        Vec3::new(-1.0, a, 0.0),
                        Vec3::new(0.0, b, 0.0),
                        Vec3::new(1.0, c, 0.0),
                    ],
                    knots: &[-1.0, 1.0],
                    knot_multiplicities: &[3, 3],
                    weights: None,
                    degree: 2,
                    form: BSplineCurveForm::Unspecified,
                })
                .unwrap(),
            )
        };
        let axis = graph(0.0, 0.0, 0.0);
        let kiss = graph(1.0, -1.0, 1.0);
        let line = graph(-0.0002, 0.0, 0.0002);
        let check = |curve: &Curve, at, tol, crosses| {
            let visit = |curve| {
                [false, true]
                    .map(|forward| TrimBranch::new(&k, curve, at, forward).unwrap().unwrap())
            };
            let a = visit(&axis);
            let [c, d] = visit(curve);
            for b in [[c, d], [d, c]] {
                assert_eq!(shallow_crossing(&k, a, b, tol).unwrap(), Some(crosses));
            }
        };
        for at in [-0.0001, 0.0, 0.0001] {
            check(&kiss, at, 1e-6, false);
            check(&line, at, 1e-6, true);
        }
        // Even an angle below the tangent comparison threshold can cross.
        check(&graph(-5e-7, 0.0, 5e-7), 0.0, 1e-8, true);
    }

    /// A crossing branch that ends just past separation still reports a crossing,
    /// and one too short to separate returns None instead of overruling the tangent test.
    #[test]
    fn shallow_crossing_does_not_clear_short_branches_that_end_early() {
        use super::{shallow_crossing, TrimBranch};
        use crate::curve::curve::Curve;
        use crate::primitive::api_curves::create_line_segment;

        fn visit<'a>(k: &Kernel, curve: &'a Curve, at: f64) -> [TrimBranch<'a>; 2] {
            [false, true].map(|forward| TrimBranch::new(k, curve, at, forward).unwrap().unwrap())
        }

        let k = Kernel::default();
        let line = |x0, y0, x1, y1| {
            Curve::from(
                create_line_segment(Vec3::new(x0, y0, 0.0), Vec3::new(x1, y1, 0.0)).unwrap(),
            )
        };
        let axis = line(-1.0, 0.0, 1.0, 0.0);
        // Slope 1e-4 at tol = 1e-6 needs ~0.01 chord to exceed tol; 0.015 falls
        // between doubling steps (0.008192 and 0.016384), so the endpoint check decides.
        let ends_past = line(-1.0, -1e-4, 0.015, 1.5e-6);
        let a = visit(&k, &axis, 0.5);
        let b = visit(&k, &ends_past, 1.0 / 1.015);
        assert_eq!(shallow_crossing(&k, a, b, 1e-6).unwrap(), Some(true));

        // A very short segment spanning the crossing cannot separate past tol before ending;
        // returning None lets the tangent test keep reporting the crossing.
        let short_span = line(-0.005, -5e-7, 0.005, 5e-7);
        let c = visit(&k, &short_span, 0.5);
        assert_eq!(shallow_crossing(&k, a, c, 1e-6).unwrap(), None);
    }

    /// Opposite edges of the bow tie cross inside both trims, including
    /// when the two diagonals are almost parallel.
    #[test]
    fn a_bow_tie_has_one_self_crossing_loop_even_at_a_shallow_angle() {
        use crate::curve::curve::Curve;
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::api_trim_ops::create_planar_faces;
        use crate::topology::face::assert_tests::self_crossing_loop_count;

        let mut k = Kernel::default();
        for h in [4.0, 0.001] {
            // Unequal lobes give the planar face constructor a nonzero area normal.
            let points = [(0., 0.), (10., h), (10., 0.), (0., 0.5 * h), (0., 0.)];
            let curves: Vec<_> = points
                .windows(2)
                .map(|pair| {
                    let point = |(x, y)| Vec3::new(x, y, 0.);
                    Curve::from(create_line_segment(point(pair[0]), point(pair[1])).unwrap())
                })
                .collect();
            let mut body = create_planar_faces(&mut k, &curves).unwrap();
            let face = body.faces().ids().next().unwrap();
            assert_eq!(self_crossing_loop_count(&k, &mut body, face).unwrap(), 1);
        }
    }

    /// A face quadratic in U and linear in V with an interior V knot at 0.5, its 3 x 3 net flat
    /// at z = 0 but for the middle point at z = 2, reaches z = 1 at (0.5, 0.5) (the quadratic
    /// Bernstein weights 1/4, 1/2, 1/4 times the middle V column) while its four boundary curves
    /// stay at z = 0. In a box of its edges and vertices, as its loose box was before #40382, an
    /// edge crossing the bulge at z = 0.75..1 would be ruled out before any solve; both the loose
    /// box and the crossing test's hold the bulge.
    #[test]
    fn the_face_box_holds_a_linear_face_that_bulges_between_interior_knots() {
        use crate::geom::extent2d::Extent2d;
        use crate::geom::tol::USE_DEFAULT;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        use crate::query::face::p1::calculate_bounding_box;
        use crate::surface::surface::Surface;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p3::new_brep;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        use crate::topology::brep_cache::{arena_identity, CacheObject};
        use crate::topology::topology_traverser::Marks;
        let point =
            |i: u32, j: u32, z: f64| CPoint::new(f64::from(i) / 2.0, f64::from(j) / 2.0, z, 1.0);
        let rows: Vec<Vec<CPoint>> = (0..3u32)
            .map(|i| {
                (0..3u32)
                    .map(|j| point(i, j, if i == 1 && j == 1 { 2.0 } else { 0.0 }))
                    .collect()
            })
            .collect();
        let net = NlSurface::new(
            rows,
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 0.5, 1.0, 1.0],
        )
        .unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(net, false));
        let mut k = Kernel::default();
        let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
        let mut state = ArenaNotifyState::new(&b);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        let keys = |f| arena_identity(CacheObject::Face(f));
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &keys,
        };
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let face =
            create_face_from_surface(&mut k, &mut b, Some(surface), &domain, &mut fenv).unwrap();
        let loose = calculate_bounding_box(&k, &b, face, false).unwrap();
        assert!(
            loose.max_at(2) >= 1.0,
            "the loose box holds the bulge: {loose:?}"
        );
        let held = super::face_box(&k, &b, face).unwrap().expect("a box");
        for (i, c) in [0.5, 0.5, 1.0].into_iter().enumerate() {
            assert!(held.min_at(i) <= c && c <= held.max_at(i), "{held:?}");
        }
    }

    /// A sheet of two squares that cross, one lying at z = 0, 1 wide, one standing across it at
    /// x = 0.5 from y = 0.25 to 0.75 and z = -0.5 to 0.5: the standing one's upright sides run
    /// through the lying one. They bound no solid, so only the test of any face finds it; with the
    /// standing one lifted to start at z = 0.5 there is nothing to find.
    #[test]
    fn a_sheet_that_crosses_itself_is_found_among_any_faces_only() {
        use super::first_crossing_of_any_face;
        use crate::geom::extent2d::Extent2d;
        use crate::geom::tol::USE_DEFAULT;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        use crate::surface::surface::Surface;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p3::new_brep;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        use crate::topology::brep_cache::{arena_identity, CacheObject};
        use crate::topology::topology_traverser::Marks;
        let lying = [
            [(0.0, 0.0, 0.0), (0.0, 1.0, 0.0)],
            [(1.0, 0.0, 0.0), (1.0, 1.0, 0.0)],
        ];
        let standing = |z: f64| {
            [
                [(0.5, 0.25, z), (0.5, 0.25, z + 1.0)],
                [(0.5, 0.75, z), (0.5, 0.75, z + 1.0)],
            ]
        };
        for (foot, crosses) in [(-0.5, true), (0.5, false)] {
            let mut k = Kernel::default();
            let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
            for corners in [lying, standing(foot)] {
                let net = corners
                    .map(|row| row.map(|(x, y, z)| CPoint::new(x, y, z, 1.0)).to_vec())
                    .to_vec();
                let knots = vec![0.0, 0.0, 1.0, 1.0];
                let net = NlSurface::new(net, 1, 1, knots.clone(), knots).unwrap();
                let surface = Surface::from(BSplineSurface::from_nurb(net, false));
                let mut state = ArenaNotifyState::new(&b);
                let mut env = state.env(None);
                let mut marks = Marks::default();
                let keys = |f| arena_identity(CacheObject::Face(f));
                let mut fenv = FaceBuildEnv {
                    env: &mut env,
                    marks: &mut marks,
                    this_face: &keys,
                };
                let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
                create_face_from_surface(&mut k, &mut b, Some(surface), &domain, &mut fenv)
                    .unwrap();
            }
            assert_eq!(b.face_list().len(), 2);
            assert_eq!(first_crossing(&k, &b).unwrap(), None);
            let found = first_crossing_of_any_face(&k, &b).unwrap();
            assert_eq!(found.is_some(), crosses, "{found:?}");
            if let Some(c) = found {
                assert!((c.at.x - 0.5).abs() < 1e-6 && c.at.z.abs() < 1e-6, "{c:?}");
            }
        }
    }

    /// Two overlapping boxes put into one body side by side with no intersection step (#33722):
    /// each box's edges run through the other's faces, and the test finds one, inside the
    /// overlap; one box alone, and the two boxes apart in one body, have none. (The operations
    /// that join bodies this way prove them apart first, `boolean::apart`; the body is made here
    /// by hand.)
    #[test]
    fn overlapping_boxes_in_one_body_cross_and_apart_ones_do_not() {
        let mut k = Kernel::default();
        let mut a = create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
        assert_eq!(first_crossing(&k, &a).unwrap(), None);
        let b = create_box(&mut k, Vec3::new(5.0, 5.0, 5.0), 10.0, 10.0, 10.0).unwrap();
        combine_brep(&mut k, &mut a, &b, None, None, true).unwrap();
        finish_side_by_side_tail(&mut k, &mut a).unwrap();
        assert_eq!(a.face_list().len(), 12);
        let c = first_crossing(&k, &a)
            .unwrap()
            .expect("the boxes' faces cross");
        // one box's edge passes through the other's face inside their common box [5, 10]^3
        for x in [c.at.x, c.at.y, c.at.z] {
            assert!((5.0 - 1e-9..=10.0 + 1e-9).contains(&x), "{c:?}");
        }
        let mut a = create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let b = create_box(&mut k, Vec3::new(20.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        combine_brep(&mut k, &mut a, &b, None, None, true).unwrap();
        finish_side_by_side_tail(&mut k, &mut a).unwrap();
        assert_eq!(first_crossing(&k, &a).unwrap(), None);
    }

    /// A box 10 x 10 x 10 and a cylinder about the vertical line through (5, 5), of radius 2, put
    /// into one body by hand, with no intersection step. From below the box to `top`: up through
    /// the box's bottom, whose crossing circle closes inside both faces, and, at `top` = 10, with
    /// its own top lying on the box's (the wall's rim lies there too). A cylinder that only stands inside the box meets nothing,
    /// and neither does one that ends on the far side of the bottom.
    #[test]
    fn a_face_runs_into_the_faces_it_crosses_or_lies_on() {
        use crate::primitive::api_primitives::create_cylinder;
        let mut k = Kernel::default();
        // the cylinder's foot and top, and how many of the box's faces run into one of its
        for (foot, top, met) in [
            (-3.0, 6.0, 1),
            (-3.0, 10.0, 3),
            (-3.0, 12.0, 2),
            (2.0, 6.0, 0),
            (-3.0, -1.0, 0),
        ] {
            let mut b = create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
            let boxed = b.face_list().to_vec();
            let pin = create_cylinder(&mut k, Vec3::new(5.0, 5.0, foot), 2.0, top - foot).unwrap();
            combine_brep(&mut k, &mut b, &pin, None, None, true).unwrap();
            finish_side_by_side_tail(&mut k, &mut b).unwrap();
            let moved: Vec<_> = boxed
                .into_iter()
                .filter(|f| b.face_list().contains(f))
                .collect();
            assert_eq!(moved.len(), 6);
            let found = faces_run_into(&k, &b, &moved).unwrap();
            assert_eq!(found.len(), met, "{foot} to {top}: {found:?}");
        }
    }

    /// The same box and a bar along X inside it, near its top. A round bar of radius 2 has its seam
    /// on its highest line or elsewhere, by the frame it is made in; a square one turned by 45 degrees
    /// has an edge there. With that line in the box's top they only touch it. A little lower they
    /// are clear of it, and a little higher they cross it. The square bar with its widest line in the
    /// top crosses there along two edges.
    #[test]
    fn a_bar_that_touches_a_face_along_a_line_does_not_run_into_it() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::primitive::api_primitives::create_cylinder_on;
        use crate::topology::brep::p5::transform;
        use crate::topology::Brep;
        let mut k = Kernel::default();
        let met = |k: &mut Kernel, bar: &Brep| {
            let mut b = create_box(k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
            let boxed = b.face_list().to_vec();
            combine_brep(k, &mut b, bar, None, None, true).unwrap();
            finish_side_by_side_tail(k, &mut b).unwrap();
            let moved: Vec<_> = boxed
                .into_iter()
                .filter(|f| b.face_list().contains(f))
                .collect();
            assert_eq!(moved.len(), 6);
            faces_run_into(k, &b, &moved).unwrap()
        };
        for (up, meets) in [(0.0, false), (-0.1, false), (0.5, true)] {
            for seam in [Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 1.0, 0.0)] {
                let axis = Vec3::new(1.0, 0.0, 0.0);
                let frame =
                    Axis2Placement::new(Vec3::new(2.0, 5.0, 8.0 + up), seam, axis.cross(seam));
                let bar = create_cylinder_on(&mut k, &frame, 2.0, 6.0).unwrap();
                let found = met(&mut k, &bar);
                assert_eq!(!found.is_empty(), meets, "round, {up}, {seam:?}: {found:?}");
            }
        }
        // the square bar is 2 mm wide, so 2 sqrt 2 high as it stands on its edge
        let half = std::f64::consts::SQRT_2;
        for (up, meets) in [(0.0, false), (-0.1, false), (0.5, true), (half, true)] {
            let s = 0.5 * half;
            let frame = Axis2Placement::new(
                Vec3::new(2.0, 5.0, 10.0 - 2.0 * half + up),
                Vec3::new(0.0, s, s),
                Vec3::new(0.0, -s, s),
            );
            let mut bar = create_box(&mut k, Vec3::ZERO, 2.0, 2.0, 6.0).unwrap();
            transform(&mut k, &mut bar, &frame, None, false).unwrap();
            let found = met(&mut k, &bar);
            assert_eq!(!found.is_empty(), meets, "square, {up}: {found:?}");
        }
    }

    /// Two boxes of one height, one moved by (5, 5): their walls cross over the whole height, at
    /// (10, 5) and (5, 10), and their caps lie on one another, so no edge runs through the inside
    /// of a face and `first_crossing` has none. With the second box 5 higher too, three walls of
    /// each pass through two of the other's. Faces of one box only meet, and boxes apart do not.
    #[test]
    fn faces_that_cross_over_their_whole_height_pass_through_each_other() {
        let mut k = Kernel::default();
        let mut pair = |at: Vec3| {
            let mut a = create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
            let b = create_box(&mut k, at, 10.0, 10.0, 10.0).unwrap();
            combine_brep(&mut k, &mut a, &b, None, None, true).unwrap();
            finish_side_by_side_tail(&mut k, &mut a).unwrap();
            let faces = a.face_list().to_vec();
            let mut met: Vec<[f64; 3]> = faces_through_others(&k, &a, &faces)
                .unwrap()
                .crossings
                .iter()
                .map(|c| c.at.to_array())
                .collect();
            met.sort_by(|x, y| x.partial_cmp(y).unwrap());
            (first_crossing(&k, &a).unwrap().is_some(), met)
        };
        let (edge, met) = pair(Vec3::new(5.0, 5.0, 0.0));
        assert!(!edge, "no edge runs through a face");
        assert_eq!(met.len(), 2, "{met:?}");
        for (at, want) in met.iter().zip([[5.0, 10.0], [10.0, 5.0]]) {
            assert!((at[0] - want[0]).abs() < 1e-9 && (at[1] - want[1]).abs() < 1e-9);
            assert!(at[2] > 0.0 && at[2] < 10.0, "{met:?}");
        }
        let (edge, met) = pair(Vec3::new(5.0, 5.0, 5.0));
        assert!(edge);
        assert_eq!(met.len(), 6, "{met:?}");
        assert!(met
            .iter()
            .flatten()
            .all(|x| (5.0 - 1e-9..=10.0 + 1e-9).contains(x)));
        assert_eq!(pair(Vec3::new(20.0, 0.0, 0.0)), (false, Vec::new()));
    }
}
