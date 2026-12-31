//! Solids that touch along a shared cut, sewn into one body: each pair of faces that lie on each
//! other is taken away and the bodies are sewn along the rims left. [`crate::stitch`] keeps such
//! solids apart, each with its own cap.

use std::cell::OnceCell;

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::measure::directions_aligned;
use solidcore_record::{Plane, Vec3};
use solidcraft_geom::{Aabb3, PlaneGeom, Vec3Geom};

use crate::surfaces::{Sew, faces_taken_away, nearest_parameter, stitch_distance, stitch_using};
use crate::{Body, KernelError, Result, boolean_record, record};

/// Points along an edge at which two faces are compared.
const STATIONS: u32 = 16;

/// How far inside an edge two faces are compared, in widths of the edge's band.
const INSIDE: f64 = 4.0;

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
/// are left out of the result. `stays_surface` and `one_way` are as in
/// [`crate::surfaces::stitch_as_surface`]. With fewer than two solids it is that stitch alone. The
/// history is over `bodies`.
///
/// # Errors
/// [`KernelError::Invalid`] where two solids meet over only a part of a face, where a solid meets
/// no other, where one stands inside another, and where the sewn body does not close.
pub fn stitch_joining_solids(bodies: &[&Body], tol: f64, stays_surface: bool, one_way: bool) -> Result<Body> {
    for body in bodies {
        body.require_brep("stitch")?;
    }
    let solids: Vec<usize> = bodies.iter().enumerate().filter(|(_, b)| !b.is_surface()).map(|(k, _)| k).collect();
    if solids.len() < 2 {
        let sew = if one_way { Sew::RequestedSheets } else { Sew::Requested };
        return stitch_using(bodies, tol, sew, stays_surface, None);
    }
    crate::guard("stitch solids", || {
        let reach = stitch_distance(bodies, tol);
        let mut gone: Vec<Vec<usize>> = vec![Vec::new(); bodies.len()];
        let mut linked: Vec<usize> = (0..bodies.len()).collect();
        let flat =
            bodies.iter().enumerate().map(|(k, b)| if solids.contains(&k) { Flat::of(b) } else { Ok(Vec::new()) }).collect::<Result<Vec<_>>>()?;
        for (n, &i) in solids.iter().enumerate() {
            for &j in solids.iter().skip(n + 1) {
                let (Some(a), Some(b), Some(fa), Some(fb)) = (bodies.get(i), bodies.get(j), flat.get(i), flat.get(j)) else { continue };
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
        joined(bodies, &mut gone, tol, Sew::OpenedSolids { sheets: one_way }, stays_surface)
    })
}

/// The bodies without their faces `gone`, sewn, refused unless they close into one skin.
fn joined(bodies: &[&Body], gone: &mut [Vec<usize>], tol: f64, sew: Sew, stays_surface: bool) -> Result<Body> {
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
    folded(&sewn, bodies)?;
    Ok(sewn)
}

/// Refuses a joined body whose faces run back along each other from an edge the bodies were joined
/// at: one solid stood inside a pocket of the other, and its sides lie on the pocket's.
fn folded(sewn: &Body, bodies: &[&Body]) -> Result<()> {
    let Some(history) = sewn.history() else { return Ok(()) };
    let solid_of = |face: usize| {
        history.faces.get(face)?.origins.iter().find_map(|o| match o {
            crate::history::FaceOrigin::Face { operand, .. } => Some(*operand).filter(|k| bodies.get(*k).is_some_and(|b| !b.is_surface())),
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

/// A flat face of a solid: its index, its plane (its normal out of the material), its box and,
/// once asked for, the points a little inside its edges, each with its edge's band.
struct Flat {
    face: usize,
    plane: Plane,
    bounds: Aabb3,
    inside: OnceCell<Vec<(Vec3, f64)>>,
}

impl Flat {
    fn of(body: &Body) -> Result<Vec<Flat>> {
        let boxes = body.face_boxes().ok_or_else(|| KernelError::Failed("stitch: a solid's faces could not be boxed".into()))?;
        Ok(boxes
            .into_iter()
            .enumerate()
            .filter_map(|(face, bounds)| body.planar_face(face).map(|plane| Flat { face, plane, bounds, inside: OnceCell::new() }))
            .collect())
    }

    /// The points a little inside the edges of this face of `body`, read once.
    fn inside(&self, body: &Body, tol: f64) -> Result<&[(Vec3, f64)]> {
        if let Some(points) = self.inside.get() {
            return Ok(points);
        }
        let points = body.points_beside_rim(self.face, STATIONS, INSIDE, tol)?;
        Ok(self.inside.get_or_init(|| points))
    }

    /// Whether this face and `other` could lie on each other within `tol`.
    fn faces(&self, other: &Flat, tol: f64) -> bool {
        let (a, b) = (&self.bounds, &other.bounds);
        let clear = a.min.x > b.max.x + tol
            || b.min.x > a.max.x + tol
            || a.min.y > b.max.y + tol
            || b.min.y > a.max.y + tol
            || a.min.z > b.max.z + tol
            || b.min.z > a.max.z + tol;
        !clear && directions_aligned((-self.plane.normal()).into(), other.plane.normal().into(), OPPOSED, false)
    }
}

/// The faces two solids meet over, as groups of `a`'s faces and the group of `b`'s that covers the
/// same ground. A cut face may be one face on one solid and several on the other.
fn shared_faces(a: &Body, fa: &[Flat], b: &Body, fb: &[Flat], tol: f64) -> Result<Vec<[Vec<usize>; 2]>> {
    let mut groups: Vec<[Vec<usize>; 2]> = Vec::new();
    for p in fa {
        for q in fb.iter().filter(|q| p.faces(q, tol)) {
            if crate::blend::cancelled() {
                return Err(crate::watch::cancelled_error("stitch"));
            }
            if !covered(a, p, b, q, tol)? && !covered(b, q, a, p, tol)? {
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

/// Whether flat face `f` of `a` lies on flat face `g` of `b` anywhere along the edges of `f`: a
/// little inside them, a few times `tol`, where a face that only shares the edge does not reach.
fn covered(a: &Body, f: &Flat, b: &Body, g: &Flat, tol: f64) -> Result<bool> {
    for &(inside, band) in f.inside(a, tol)? {
        // Near a sharp corner the step in can leave its own face again.
        if near(&g.bounds, inside, tol)
            && b.point_lies_on_face(g.face, inside, tol)?.is_some()
            && a.point_lies_on_face(f.face, inside, band)?.is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `p` is within `tol` of box `b` along each axis.
fn near(b: &Aabb3, p: Vec3, tol: f64) -> bool {
    let along = |p: f64, min: f64, max: f64| p >= min - tol && p <= max + tol;
    along(p.x, b.min.x, b.max.x) && along(p.y, b.min.y, b.max.y) && along(p.z, b.min.z, b.max.z)
}

/// The edges around a group of faces.
struct Rim(Vec<RimEdge>);

struct RimEdge {
    curve: ExactCurve,
    interval: [f64; 2],
    /// Points evenly along it, and their box.
    points: Vec<Vec3>,
    bounds: Aabb3,
    /// The longest step between two of the points: no point of the edge is further from one.
    chord: f64,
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
            Some(RimEdge { curve, interval: edge.interval, points, bounds, chord })
        };
        edges
            .into_iter()
            .map(|e| read(e).ok_or_else(|| KernelError::Failed("stitch: an edge of a shared face could not be read".into())))
            .collect::<Result<_>>()
            .map(Rim)
    }

    /// Whether every edge of this rim runs along `other` within `tol`.
    fn follows(&self, other: &Rim, tol: f64) -> bool {
        self.0.iter().all(|edge| edge.points.iter().step_by((CHORDS / STATIONS) as usize).all(|p| other.reaches(*p, tol)))
    }

    fn reaches(&self, p: Vec3, tol: f64) -> bool {
        self.0.iter().filter(|edge| near(&edge.bounds, p, tol + edge.chord)).any(|edge| {
            let nearest = edge.points.iter().map(|q| q.dist(p)).fold(f64::INFINITY, f64::min);
            nearest <= tol || (nearest <= tol + edge.chord && nearest_parameter(&edge.curve, edge.interval, p).is_some_and(|(_, d)| d <= tol))
        })
    }
}

#[cfg(test)]
#[path = "stitch_solids_tests.rs"]
mod tests;
