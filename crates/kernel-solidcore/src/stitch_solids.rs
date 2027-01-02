//! Solids that touch along a shared cut, sewn into one body: each pair of faces that lie on each
//! other is taken away and the bodies are sewn along the rims left. [`crate::stitch`] keeps such
//! solids apart, each with its own cap.

use std::cell::OnceCell;

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::measure::{directions_aligned, points_beside_crossing};
use solidcore_record::{Plane, Vec3};
use solidcraft_geom::{Aabb3, PlaneGeom, Vec3Geom};

use crate::surfaces::{Sew, faces_taken_away, nearest_parameter, stitch_distance, stitch_using};
use crate::{Body, KernelError, Result, boolean_record, record};

/// Points along an edge at which two faces are compared.
const STATIONS: u32 = 16;

/// How far inside an edge two faces are compared, in widths of the edge's band.
const INSIDE: f64 = 4.0;

/// How far from both rims two faces must still lie on each other to overlap there, in tolerances:
/// each may lie one off the other, so nearer a rim they may only touch along it.
const CLEAR: f64 = 2.0;

/// The least sine between two edges for a corner of an overlap to be looked into.
const CORNER: f64 = 0.1;

/// Pieces of an edge boxed apart, so that only those near a point are searched.
const CHORDS: u32 = 64;

/// How nearly two faces' planes must face each other: the cosine between one normal and the
/// other reversed. Their rims are compared point by point
/// afterwards; this only keeps faces that cross out of that comparison.
const OPPOSED: f64 = 0.999;

fn invalid(message: impl Into<String>) -> KernelError {
    KernelError::Invalid(message.into())
}

/// `bodies` sewn as [`crate::surfaces::stitch_at_requested_tolerance`] sews them, with the solids
/// among them joined into one through the flat faces they meet over: faces of two solids that face
/// each other within `tol` (the bodies' working tolerance when not positive) and have the same rim
/// are left out of the result. A surface body with no open edge counts as the solid it closes, as a
/// join kept a surface body is joined on. `stays_surface` and `one_way` are as in
/// [`crate::surfaces::stitch_as_surface`]. With fewer than two solids it is that stitch alone. The
/// history is over `bodies`.
///
/// # Errors
/// [`KernelError::Invalid`] where two solids meet over only a part of a face or, besides, over faces
/// that are not flat, where a solid meets no other, where one stands inside another, and where the
/// sewn body does not close.
pub fn stitch_joining_solids(bodies: &[&Body], tol: f64, stays_surface: bool, one_way: bool) -> Result<Body> {
    for body in bodies {
        body.require_brep("stitch")?;
    }
    let closed = bodies.iter().map(|b| closes(b)).collect::<Result<Vec<_>>>()?;
    let solids: Vec<usize> = closed.iter().enumerate().filter(|(_, c)| **c).map(|(k, _)| k).collect();
    if solids.len() < 2 {
        let sew = if one_way { Sew::RequestedSheets } else { Sew::Requested };
        return stitch_using(bodies, tol, sew, stays_surface, None);
    }
    crate::guard("stitch solids", || {
        let reach = stitch_distance(bodies, tol);
        let mut gone: Vec<Vec<usize>> = vec![Vec::new(); bodies.len()];
        let mut linked: Vec<usize> = (0..bodies.len()).collect();
        let skins = bodies.iter().zip(&closed).map(|(b, c)| if *c { Side::of(b) } else { Ok(Vec::new()) }).collect::<Result<Vec<_>>>()?;
        for (n, &i) in solids.iter().enumerate() {
            for &j in solids.iter().skip(n + 1) {
                let (Some(a), Some(b), Some(fa), Some(fb)) = (bodies.get(i), bodies.get(j), skins.get(i), skins.get(j)) else { continue };
                let shared = shared_faces(a, fa, b, fb, reach)?;
                if shared.is_empty() {
                    continue;
                }
                for (k, side) in [(i, 0), (j, 1)] {
                    if let Some(gone) = gone.get_mut(k) {
                        gone.extend(shared.iter().flat_map(|pair| pair.get(side).cloned().unwrap_or_default()));
                    }
                }
                let (from, to) = (linked.get(j).copied(), linked.get(i).copied());
                if let (Some(from), Some(to)) = (from, to) {
                    linked.iter_mut().filter(|l| **l == from).for_each(|l| *l = to);
                }
            }
        }
        let first = solids.first().and_then(|k| linked.get(*k)).copied();
        if let Some(apart) = solids.iter().position(|k| linked.get(*k).copied() != first) {
            return Err(invalid(format!(
                "stitch: solid {} of {} has no whole flat face in common with the others, so they cannot be joined into one: \
                 move them together or use a larger tolerance",
                apart + 1,
                solids.len()
            )));
        }
        let made = joined(bodies, &closed, &mut gone, tol, Sew::OpenedSolids { sheets: one_way }, stays_surface)?;
        for (n, &i) in solids.iter().enumerate() {
            for &j in solids.iter().skip(n + 1) {
                let left = |k: usize| Some((*bodies.get(k)?, skins.get(k)?.as_slice(), gone.get(k)?.as_slice()));
                let (Some(a), Some(b)) = (left(i), left(j)) else { continue };
                if meet_elsewhere(a, b, reach)? {
                    return Err(invalid(
                        "stitch: two of the solids also meet over faces that are not flat, which would stay inside the joined body: \
                         use Combine with Join instead",
                    ));
                }
            }
        }
        Ok(made)
    })
}

/// Whether `body` is a solid, or a surface body that encloses one.
fn closes(body: &Body) -> Result<bool> {
    Ok(!body.is_surface() || body.open_edge_count()? == 0)
}

/// A solid with its faces, and those of them left out of the joined body.
type Opened<'a> = (&'a Body, &'a [Side], &'a [usize]);

/// Whether a face kept of one solid lies on a face kept of the other, their materials apart.
fn meet_elsewhere((a, fa, gone_a): Opened, (b, fb, gone_b): Opened, tol: f64) -> Result<bool> {
    let kept_b: Vec<&Side> = fb.iter().filter(|q| !gone_b.contains(&q.face)).collect();
    for p in fa.iter().filter(|p| !gone_a.contains(&p.face)) {
        for q in kept_b.iter().filter(|q| p.near(q, tol)) {
            if crate::blend::cancelled() {
                return Err(crate::watch::cancelled_error("stitch"));
            }
            // Flat faces that do not face each other cannot lie on each other.
            if p.plane.is_some() && q.plane.is_some() && !p.faces(q, tol) {
                continue;
            }
            let tries: [&dyn Fn() -> Result<Option<Vec3>>; 3] =
                [&|| covered(a, p, b, q, tol), &|| covered(b, q, a, p, tol), &|| overlap_corner(a, p, b, q, tol)];
            for found in tries {
                let Some(at) = found()? else { continue };
                if let (Some(u), Some(v)) = (a.face_normal_at(p.face, at)?, b.face_normal_at(q.face, at)?)
                    && directions_aligned((-u).into(), v.into(), OPPOSED, false)
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// The bodies without their faces `gone`, sewn, refused where that leaves an edge open. A join that
/// closes round a cavity has a skin for each side of it.
fn joined(bodies: &[&Body], closed: &[bool], gone: &mut [Vec<usize>], tol: f64, sew: Sew, stays_surface: bool) -> Result<Body> {
    // The distance of the whole bodies: opened, they can only be smaller.
    let tol = if tol.is_finite() && tol > 0.0 { tol } else { stitch_distance(bodies, tol) };
    let counts = record::counts(bodies);
    let opened = bodies
        .iter()
        .zip(gone.iter_mut())
        .enumerate()
        .map(|(k, (body, faces))| {
            faces.sort_unstable();
            faces.dedup();
            if faces.is_empty() {
                return Ok(boolean_record::operand(body, k, &counts));
            }
            let open = faces_taken_away(body, faces)?;
            let history = boolean_record::placed(open.history().cloned(), k, bodies.len());
            Ok(open.with_checked_history(history, &counts))
        })
        .collect::<Result<Vec<_>>>()?;
    let open_before: usize = bodies.iter().map(|b| if b.is_surface() { b.open_edge_count() } else { Ok(0) }).sum::<Result<usize>>()?;
    let sewn = stitch_using(&opened.iter().collect::<Vec<_>>(), tol, sew, stays_surface, None)?;
    if sewn.open_edge_count()? > open_before {
        return Err(invalid(
            "stitch: the solids' edges do not all meet around the faces they share, so the joined body would stay open: \
             use a larger tolerance, or use Combine with Join",
        ));
    }
    let history = (|| {
        let histories = opened.iter().map(Body::history).collect::<Option<Vec<_>>>()?;
        boolean_record::composed(sewn.history()?.clone().over(&histories))
    })();
    let sewn = sewn.with_checked_history(history, &counts);
    folded(&sewn, closed)?;
    Ok(sewn)
}

/// Refuses a joined body whose faces run back along each other from an edge the bodies were joined
/// at: one solid stood inside a pocket of the other, and its sides lie on the pocket's.
fn folded(sewn: &Body, closed: &[bool]) -> Result<()> {
    let Some(history) = sewn.history() else { return Ok(()) };
    let solid_of = |face: usize| {
        history.faces.get(face)?.origins.iter().find_map(|o| match o {
            crate::history::FaceOrigin::Face { operand, .. } => Some(*operand).filter(|k| closed.get(*k).is_some_and(|c| *c)),
            _ => None,
        })
    };
    let topology = sewn.topology();
    let seams: Vec<(usize, [usize; 2])> = (0..sewn.edge_count())
        .filter_map(|edge| {
            let &[f, g] = topology.edge_faces(edge).as_slice() else { return None };
            (solid_of(f)? != solid_of(g)?).then_some((edge, [f, g]))
        })
        .collect();
    if sewn.edges_inward(&seams)?.into_iter().any(|[u, v]| directions_aligned(u, v, 1.0 - 1e-6, false)) {
        return Err(invalid("stitch: one solid stands inside a pocket of the other, with their sides on each other: use Combine with Join instead"));
    }
    Ok(())
}

/// A face of a solid: its index, its plane where it is flat (its normal out of the material), its
/// box and, once asked for, points of it off its edges, each with its edge's band.
struct Side {
    face: usize,
    plane: Option<Plane>,
    bounds: Aabb3,
    inside: OnceCell<Vec<(Vec3, f64)>>,
    rim: OnceCell<Rim>,
}

impl Side {
    fn of(body: &Body) -> Result<Vec<Side>> {
        let boxes = body.face_boxes().ok_or_else(|| KernelError::Failed("stitch: a solid's faces could not be boxed".into()))?;
        Ok(boxes
            .into_iter()
            .enumerate()
            .map(|(face, bounds)| Side { face, plane: body.planar_face(face), bounds, inside: OnceCell::new(), rim: OnceCell::new() })
            .collect())
    }

    /// The points a little inside the edges of this face of `body`, read once; the kernel's point
    /// inside it where it is too narrow for any of those to lie on it.
    fn inside(&self, body: &Body, tol: f64) -> Result<&[(Vec3, f64)]> {
        if let Some(points) = self.inside.get() {
            return Ok(points);
        }
        let mut points = body.points_beside_rim(self.face, STATIONS, INSIDE, tol)?;
        let mut on_it = false;
        for &(p, band) in &points {
            if body.point_lies_on_face(self.face, p, band)?.is_some() {
                on_it = true;
                break;
            }
        }
        if !on_it {
            points = body.points_inside_faces(&[self.face])?.into_iter().flatten().map(|(p, _)| (p, tol)).collect();
        }
        Ok(self.inside.get_or_init(|| points))
    }

    /// The edges around this face of `body`, read once.
    fn rim(&self, body: &Body) -> Result<&Rim> {
        if let Some(rim) = self.rim.get() {
            return Ok(rim);
        }
        let rim = Rim::of(body, &[self.face])?;
        Ok(self.rim.get_or_init(|| rim))
    }

    /// Whether the box of this face is within `tol` of that of `other`.
    fn near(&self, other: &Side, tol: f64) -> bool {
        self.bounds.distance_to_box(&other.bounds) <= tol
    }

    /// Whether this face and `other` are flat and could lie on each other within `tol`.
    fn faces(&self, other: &Side, tol: f64) -> bool {
        let (Some(a), Some(b)) = (&self.plane, &other.plane) else { return false };
        self.near(other, tol) && directions_aligned((-a.normal()).into(), b.normal().into(), OPPOSED, false)
    }
}

/// The faces two solids meet over, as groups of `a`'s faces and the group of `b`'s that covers the
/// same ground. A cut face may be one face on one solid and several on the other.
fn shared_faces(a: &Body, fa: &[Side], b: &Body, fb: &[Side], tol: f64) -> Result<Vec<[Vec<usize>; 2]>> {
    let mut groups: Vec<[Vec<usize>; 2]> = Vec::new();
    for p in fa {
        for q in fb.iter().filter(|q| p.faces(q, tol)) {
            if crate::blend::cancelled() {
                return Err(crate::watch::cancelled_error("stitch"));
            }
            if covered(a, p, b, q, tol)?.is_none() && covered(b, q, a, p, tol)?.is_none() && overlap_corner(a, p, b, q, tol)?.is_none() {
                continue;
            }
            // The groups either face is in become one with this pair.
            let (mut own, rest): (Vec<_>, Vec<_>) = groups.into_iter().partition(|[x, y]| x.contains(&p.face) || y.contains(&q.face));
            own.push([vec![p.face], vec![q.face]]);
            let mut group = own.into_iter().fold([Vec::new(), Vec::new()], |[mut x, mut y], [u, v]| {
                x.extend(u);
                y.extend(v);
                [x, y]
            });
            for side in &mut group {
                side.sort_unstable();
                side.dedup();
            }
            groups = rest;
            groups.push(group);
        }
    }
    for [x, y] in &groups {
        let (rim_a, rim_b) = (Rim::of(a, x)?, Rim::of(b, y)?);
        if !rim_a.follows(&rim_b, tol) || !rim_b.follows(&rim_a, tol) {
            return Err(invalid(
                "stitch: two of the solids meet over only a part of a face, so there is no shared edge to sew them along: use Combine with Join instead",
            ));
        }
    }
    Ok(groups)
}

/// Where face `f` of `a` lies on face `g` of `b` along the edges of `f`, if it does: a little inside
/// them, a few times `tol`, where a face that only shares the edge does not reach.
fn covered(a: &Body, f: &Side, b: &Body, g: &Side, tol: f64) -> Result<Option<Vec3>> {
    for &(inside, band) in f.inside(a, tol)? {
        // Near a sharp corner the step in can leave its own face again.
        if near(&g.bounds, inside, tol)
            && b.point_lies_on_face(g.face, inside, tol)?.is_some()
            && a.point_lies_on_face(f.face, inside, band)?.is_some()
        {
            return Ok(Some(inside));
        }
    }
    Ok(None)
}

/// Where face `f` of `a` and face `g` of `b` lie on each other in a corner of the ground they share,
/// which may be far smaller than the steps between the points of [`covered`]. Unless a whole loop of
/// one face bounds it, that ground has a corner where two edges of one face meet or where an edge
/// of one crosses an edge of the other. The four points [`INSIDE`] tolerances from both edges there
/// are tried; one counts where it lies on both faces, more than [`CLEAR`] tolerances from the
/// edges of either. Edges that meet at less than [`CORNER`], and ground narrower than a few
/// tolerances, are passed over, as is a pair of edges the kernel cannot intersect.
fn overlap_corner(a: &Body, f: &Side, b: &Body, g: &Side, tol: f64) -> Result<Option<Vec3>> {
    let (rim_f, rim_g) = (f.rim(a)?, g.rim(b)?);
    let on_both = |corner: &Corner| -> Result<Option<Vec3>> {
        if !near(&f.bounds, corner.at, tol) || !near(&g.bounds, corner.at, tol) {
            return Ok(None);
        }
        for p in corner.points_beside(INSIDE * tol) {
            if near(&f.bounds, p, tol)
                && near(&g.bounds, p, tol)
                && a.point_lies_on_face(f.face, p, tol)?.is_some()
                && b.point_lies_on_face(g.face, p, tol)?.is_some()
                && !rim_f.reaches(p, CLEAR * tol)
                && !rim_g.reaches(p, CLEAR * tol)
            {
                return Ok(Some(p));
            }
        }
        Ok(None)
    };
    for corner in rim_f.corners(tol).iter().chain(rim_g.corners(tol)) {
        if let Some(p) = on_both(corner)? {
            return Ok(Some(p));
        }
    }
    for e in &rim_f.edges {
        for h in rim_g.edges.iter().filter(|h| e.bounds.distance_to_box(&h.bounds) <= tol + e.chord + h.chord) {
            if crate::blend::cancelled() {
                return Err(crate::watch::cancelled_error("stitch"));
            }
            for corner in e.crossings(a, h, b, tol) {
                if let Some(p) = on_both(&corner)? {
                    return Ok(Some(p));
                }
            }
        }
    }
    Ok(None)
}

/// A point where two edges meet, with each edge's direction there.
struct Corner {
    at: Vec3,
    along: [Vec3; 2],
}

impl Corner {
    /// The four points `off` from both edges' tangents, one in each angle between them; none where
    /// the edges run nearly along each other.
    fn points_beside(&self, off: f64) -> impl Iterator<Item = Vec3> {
        points_beside_crossing(self.at.into(), self.along.map(Into::into), off, CORNER).into_iter().flatten().map(Vec3::from)
    }
}

/// Whether `p` is within `tol` of box `b` along each axis.
fn near(b: &Aabb3, p: Vec3, tol: f64) -> bool {
    let along = |p: f64, min: f64, max: f64| p >= min - tol && p <= max + tol;
    along(p.x, b.min.x, b.max.x) && along(p.y, b.min.y, b.max.y) && along(p.z, b.min.z, b.max.z)
}

/// The edges around a group of faces and, once asked for, the corners where they meet.
struct Rim {
    edges: Vec<RimEdge>,
    corners: OnceCell<Vec<Corner>>,
}

struct RimEdge {
    /// Its index in the body.
    edge: usize,
    curve: ExactCurve,
    interval: [f64; 2],
    /// Points evenly along it, and their box.
    points: Vec<Vec3>,
    bounds: Aabb3,
    /// The longest step between two of the points: no point of the edge is further from one.
    chord: f64,
}

impl RimEdge {
    /// Its two ends, each with the edge's direction there.
    fn ends(&self) -> impl Iterator<Item = (Vec3, Vec3)> {
        self.interval.into_iter().filter_map(|t| Some((self.curve.point(t)?, self.direction(t)?)))
    }

    /// Where this edge of `a` crosses `other` of `b` within `tol`, or starts to run along it.
    fn crossings(&self, a: &Body, other: &RimEdge, b: &Body, tol: f64) -> Vec<Corner> {
        let (Some(e), Some(h)) = (a.record().edges.get(self.edge), b.record().edges.get(other.edge)) else { return Vec::new() };
        solidcore_ops::curve::crossings_over((e.parameters(), e.interval), (h.parameters(), h.interval), None, tol)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|x| Some(Corner { at: Vec3::from(x.on_a), along: [self.direction(x.a)?, other.direction(x.b)?] }))
            .collect()
    }

    fn direction(&self, t: f64) -> Option<Vec3> {
        self.curve.derivative(t).map(Vec3::from)
    }
}

impl Rim {
    fn of(body: &Body, faces: &[usize]) -> Result<Rim> {
        let edges = body.rim_edges(faces)?;
        let read = |e: usize| {
            let edge = body.record().edges.get(e)?;
            let curve = ExactCurve::read(edge.parameters()).ok()?;
            let [t0, t1] = edge.interval;
            let points = (0..=CHORDS).map(|k| curve.point(t0 + (t1 - t0) * f64::from(k) / f64::from(CHORDS))).collect::<Option<Vec<_>>>()?;
            let chord = points.windows(2).map(|w| if let [a, b] = w { a.dist(*b) } else { 0.0 }).fold(0.0, f64::max);
            let mut bounds = Aabb3::EMPTY;
            points.iter().for_each(|p| bounds.add(*p));
            Some(RimEdge { edge: e, curve, interval: edge.interval, points, bounds, chord })
        };
        edges
            .into_iter()
            .map(|e| read(e).ok_or_else(|| KernelError::Failed("stitch: an edge of a shared face could not be read".into())))
            .collect::<Result<_>>()
            .map(|edges| Rim { edges, corners: OnceCell::new() })
    }

    /// Where two of these edges end within `tol` of each other, found once.
    fn corners(&self, tol: f64) -> &[Corner] {
        self.corners.get_or_init(|| {
            let ends: Vec<(Vec3, Vec3)> = self.edges.iter().flat_map(RimEdge::ends).collect();
            let pairs = ends.iter().enumerate().flat_map(|(n, x)| ends.iter().skip(n + 1).map(move |y| (x, y)));
            pairs.filter(|((p, _), (q, _))| p.dist(*q) <= tol).map(|((p, u), (_, v))| Corner { at: *p, along: [*u, *v] }).collect()
        })
    }

    /// Whether every edge of this rim runs along `other` within `tol`.
    fn follows(&self, other: &Rim, tol: f64) -> bool {
        self.edges.iter().all(|edge| edge.points.iter().step_by((CHORDS / STATIONS) as usize).all(|p| other.reaches(*p, tol)))
    }

    fn reaches(&self, p: Vec3, tol: f64) -> bool {
        self.edges.iter().filter(|edge| near(&edge.bounds, p, tol + edge.chord)).any(|edge| {
            let nearest = edge.points.iter().map(|q| q.dist(p)).fold(f64::INFINITY, f64::min);
            nearest <= tol || (nearest <= tol + edge.chord && nearest_parameter(&edge.curve, edge.interval, p).is_some_and(|(_, d)| d <= tol))
        })
    }
}

#[cfg(test)]
#[path = "stitch_solids_tests.rs"]
mod tests;
