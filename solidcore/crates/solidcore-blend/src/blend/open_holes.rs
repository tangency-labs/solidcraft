//! The holes a concave blend rolls over or past: found by the faces round them, wherever they come
//! out (in the flat faces beside the edge, in the round at the top of a low wall, across both), so
//! that an application can close them and see whether the blend builds without them (solidcraft#42428).
//!
//! A hole here is a connected set of faces that the material turns inwards between, or that run on
//! smoothly into each other, and that ends all round at edges where the material falls away: the walls
//! and the floor of a bore or a slot. What stands on a face (a pin, a boss) is joined to it at an edge
//! that turns inwards, so it is one set with that face and is none. A narrower hole in the floor or the
//! step of a wider one belongs to it.

use crate::blend::carried_face::{face_normal_at, wall_support, SQUARE};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::eval::Frame;
use crate::geom::vector2d::Point2;
use crate::prism::profile::Loop2;
use crate::prism::section::plane_section_regions;
use crate::surface::implicit::AnalyticSupport;
use crate::topology::face::p4 as face_p4;
use crate::topology::{edge, EdgeId, FaceId};
use crate::{Brep, Kernel, Result, Vec3};
use std::collections::{BTreeMap, BTreeSet};

/// How far from a picked edge, as a multiple of the blend's radius or larger distance, a hole is still
/// looked for. The ball touches both faces within its diameter of the edge wherever they stand at 60
/// degrees or more to each other.
const NEAR: f64 = 2.0;

/// The most faces one hole may have: beside a part's own faces it is a small thing.
const MOST_FACES: usize = 64;

/// How near to one the cosine between two faces' normals at their edge is where they run on smoothly.
const SMOOTH: f64 = 1.0 - 1e-9;

/// The least tolerance a section's pieces are joined within.
const MIN_SECTION_TOL: f64 = 1e-7;

/// A hole near a picked edge ([`open_holes`]).
#[derive(Debug, Clone, PartialEq)]
pub struct OpenHole {
    /// Its faces: walls, steps and floor.
    pub faces: Vec<FaceId>,
    /// The middle of its opening nearest to a picked edge.
    pub at: Vec3,
}

/// One set of faces with the edges it ends at.
struct Set {
    faces: BTreeSet<FaceId>,
    rim: BTreeSet<EdgeId>,
}

/// Points along the edge `e`, its ends included.
fn points(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Vec<Vec3>> {
    const STEPS: u32 = 16;
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(Vec::new());
    };
    let span = edge::interval(b, e)?;
    (0..=STEPS)
        .map(|i| {
            let t = span.evaluate(f64::from(i) / f64::from(STEPS));
            curve.evaluate_point(k, t).map(|p| Vec3::new(p.x, p.y, p.z))
        })
        .collect()
}

/// How far the nearest of `points` lies from the polyline `line`.
fn distance(points: &[Vec3], line: &[Vec3]) -> f64 {
    let mut least = f64::INFINITY;
    for p in points {
        for (a, b) in line.iter().zip(line.iter().skip(1)) {
            let along = *b - *a;
            let square = along.dot(along);
            let t = if square > 0.0 {
                ((*p - *a).dot(along) / square).clamp(0.0, 1.0)
            } else {
                0.0
            };
            least = least.min((*p - (*a + along * t)).length());
        }
    }
    least
}

/// The edges of `face`, each once.
fn edges_of(b: &mut Brep, face: FaceId) -> Result<BTreeSet<EdgeId>> {
    Ok(face_p4::edges(b, face, None, false, None)?
        .into_iter()
        .collect())
}

/// Whether two faces are one set across their edge `e`: the material turns inwards there, or the one
/// runs on smoothly into the other.
fn joined(k: &Kernel, b: &mut Brep, e: EdgeId, faces: [FaceId; 2]) -> Result<bool> {
    if is_concave_edge(k, b, e)? {
        return Ok(true);
    }
    let at = points(k, b, e)?;
    let Some(&middle) = at.get(at.len() / 2) else {
        return Ok(false);
    };
    let accept = b.tolerance().max(edge::tolerance(b, e)?) * 10.0;
    let [one, other] = faces;
    let normals = (
        face_normal_at(k, b, one, middle, accept)?,
        face_normal_at(k, b, other, middle, accept)?,
    );
    Ok(match normals {
        (Some(m), Some(n)) => m.dot(n) >= SMOOTH,
        // not told apart: one set, so that it is taken for no hole
        _ => true,
    })
}

/// The set `face` is in, or `None` where it holds one of `beside` or is too large for a hole.
fn set_of(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    beside: &BTreeSet<FaceId>,
) -> Result<Option<Set>> {
    let mut faces = BTreeSet::from([face]);
    let mut rim = BTreeSet::new();
    let mut open = vec![face];
    while let Some(face) = open.pop() {
        if beside.contains(&face) || faces.len() > MOST_FACES {
            return Ok(None);
        }
        for e in edges_of(b, face)? {
            for next in edge::faces(b, e, None)? {
                if next == face {
                    continue;
                }
                if faces.contains(&next) {
                    continue;
                }
                if joined(k, b, e, [face, next])? {
                    faces.insert(next);
                    open.push(next);
                } else {
                    rim.insert(e);
                }
            }
        }
    }
    // an edge both of whose faces came in by another way is no end
    let mut ends = BTreeSet::new();
    for e in rim {
        if edge::faces(b, e, None)?.iter().any(|f| !faces.contains(f)) {
            ends.insert(e);
        }
    }
    Ok(Some(Set { faces, rim: ends }))
}

/// The direction the walls of `set` beside its ends run along, all of them: the axis of a cylinder
/// or a cone, or the line two flat ones share. `None` for walls of any other kind, or not of one direction.
fn direction(k: &Kernel, b: &Brep, set: &Set) -> Result<Option<Vec3>> {
    let mut axis: Option<Vec3> = None;
    let mut flat: Vec<Vec3> = Vec::new();
    let mut walls = BTreeSet::new();
    for &e in &set.rim {
        walls.extend(edge::faces(b, e, None)?);
    }
    for wall in walls.into_iter().filter(|f| set.faces.contains(f)) {
        match wall_support(k, b, wall)? {
            Some(AnalyticSupport::Plane { placement, .. }) => flat.push(placement.z_axis()),
            Some(
                AnalyticSupport::Cylinder { placement, .. }
                | AnalyticSupport::Cone { placement, .. },
            ) => {
                let here = placement.z_axis();
                if axis.is_some_and(|a| a.cross(here).length() > SQUARE) {
                    return Ok(None);
                }
                axis = Some(here);
            }
            _ => return Ok(None),
        }
    }
    let cylinder = axis.is_some();
    let first = flat.first().copied();
    let crossed = first.and_then(|n| {
        let across = flat.iter().map(|m| n.cross(*m));
        across.max_by(|a, b| a.length().total_cmp(&b.length()))
    });
    let Some(axis) = axis.or_else(|| crossed.filter(|c| c.length() > SQUARE)) else {
        return Ok(None);
    };
    let along = axis.unitize()?;
    // the step a narrower hole goes down from lies across the walls: told from a wall only where a
    // cylinder gives the direction
    let step = |n: &Vec3| cylinder && n.cross(along).length() <= SQUARE;
    Ok(flat
        .iter()
        .all(|n| n.dot(along).abs() <= SQUARE || step(n))
        .then_some(along))
}

/// The ends of `set`, each the edges of one opening.
fn mouths(b: &Brep, set: &Set) -> Result<Vec<Vec<EdgeId>>> {
    let mut out: Vec<(BTreeSet<_>, Vec<EdgeId>)> = Vec::new();
    for &e in &set.rim {
        let mut ends: BTreeSet<_> = edge::vertices(b, e, None)?.into_iter().flatten().collect();
        let mut edges = vec![e];
        let (touching, apart): (Vec<_>, Vec<_>) = std::mem::take(&mut out)
            .into_iter()
            .partition(|(seen, _)| !seen.is_disjoint(&ends));
        for (seen, more) in touching {
            ends.extend(seen);
            edges.extend(more);
        }
        out = apart;
        out.push((ends, edges));
    }
    Ok(out.into_iter().map(|(_, edges)| edges).collect())
}

/// The box round `outline`'s points: its lowest and highest.
fn box_of(outline: &Loop2) -> [Point2; 2] {
    const STEPS: u32 = 32;
    let mut lo = Point2::new(f64::INFINITY, f64::INFINITY);
    let mut hi = Point2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    for seg in &outline.segs {
        for i in 0..STEPS {
            let p = seg.point_at(f64::from(i) / f64::from(STEPS));
            lo = Point2::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = Point2::new(hi.x.max(p.x), hi.y.max(p.y));
        }
    }
    [lo, hi]
}

/// The middle of the box round `points`.
fn middle_of(points: &[Vec3]) -> Option<Vec3> {
    let first = *points.first()?;
    let (low, high) = points.iter().fold((first, first), |(l, h), p| {
        (
            Vec3::new(l.x.min(p.x), l.y.min(p.y), l.z.min(p.z)),
            Vec3::new(h.x.max(p.x), h.y.max(p.y), h.z.max(p.z)),
        )
    });
    Some((low + high) * 0.5)
}

/// The hole `set` is, seen from its opening nearest to `picked`, or `None` where none comes out within
/// [`NEAR`] of `reach` from there, or where it doesn't close: the part cut square to its walls halfway
/// from that opening to the next edge in it must show a hole within the opening. The gap under a step
/// that overhangs its plate ends at falling edges all round too, and shows none.
fn hole(
    k: &Kernel,
    b: &mut Brep,
    set: Set,
    picked: &[Vec<Vec3>],
    reach: f64,
) -> Result<Option<OpenHole>> {
    let Some(axis) = direction(k, b, &set)? else {
        return Ok(None);
    };
    let mut nearest: Option<(f64, Vec<Vec3>)> = None;
    for mouth in mouths(b, &set)? {
        let mut at = Vec::new();
        for e in mouth {
            at.extend(points(k, b, e)?);
        }
        let away = picked
            .iter()
            .map(|line| distance(&at, line))
            .fold(f64::INFINITY, f64::min);
        if away <= NEAR * reach && nearest.as_ref().is_none_or(|(least, _)| away < *least) {
            nearest = Some((away, at));
        }
    }
    let Some((mouth, at)) = nearest.and_then(|(_, m)| middle_of(&m).map(|at| (m, at))) else {
        return Ok(None);
    };
    let tol = b.tolerance().max(MIN_SECTION_TOL);
    let mut ends = Vec::new();
    for &f in &set.faces {
        for e in edges_of(b, f)? {
            ends.extend(points(k, b, e)?);
        }
    }
    let up = match middle_of(&ends) {
        Some(m) if (at - m).dot(axis) < 0.0 => -axis,
        _ => axis,
    };
    let level = |p: &Vec3| p.dot(up);
    let low = mouth.iter().map(level).fold(f64::INFINITY, f64::min);
    let next = ends
        .iter()
        .map(level)
        .filter(|s| *s < low - 10.0 * tol)
        .fold(f64::NEG_INFINITY, f64::max);
    let across = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)]
        .into_iter()
        .min_by(|a, b| a.dot(up).abs().total_cmp(&b.dot(up).abs()));
    let (Some(across), true) = (across, next.is_finite()) else {
        return Ok(None);
    };
    let x = (across - up * across.dot(up)).unitize()?;
    let y = up.cross(x);
    let origin = at + up * (0.5 * (low + next) - level(&at));
    let frame = Frame {
        origin: [origin.x, origin.y, origin.z],
        x_axis: [x.x, x.y, x.z],
        y_axis: [y.x, y.y, y.z],
    };
    let side = |of: Vec3| {
        mouth
            .iter()
            .map(|p| (*p - origin).dot(of).abs())
            .fold(0.0_f64, f64::max)
    };
    let (wide, high) = (side(x), side(y));
    // the mouth is read at some of its points only
    let room = 0.05 * wide.max(high);
    let within = |outline: &Loop2| {
        box_of(outline)
            .iter()
            .all(|p| p.x.abs() <= wide + room && p.y.abs() <= high + room)
    };
    let shows = plane_section_regions(k, b, &frame, tol)?
        .iter()
        .flat_map(|r| &r.holes)
        .any(within);
    Ok(shows.then(|| OpenHole {
        faces: set.faces.into_iter().collect(),
        at,
    }))
}

/// The holes that come out within [`NEAR`] of `reach`, the radius or larger distance of a blend of
/// `picked`, from one of these edges, where one of the edges is concave: what the blend adds could
/// cover them, or be stopped by them. Not a hole one of the faces beside the picked edges belongs to.
///
/// # Errors
/// Those of the reads of edges, faces and sections.
pub fn open_holes(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    reach: f64,
) -> Result<Vec<OpenHole>> {
    let mut concave = false;
    for &e in picked {
        concave = concave || is_concave_edge(k, b, e)?;
    }
    if !concave {
        return Ok(Vec::new());
    }
    let mut lines = Vec::new();
    let mut beside = BTreeSet::new();
    for &e in picked {
        lines.push(points(k, b, e)?);
        beside.extend(edge::faces(b, e, None)?);
    }
    // the faces near the edges, each reached over an edge near them
    let mut seen = beside.clone();
    let mut open: Vec<FaceId> = beside.iter().copied().collect();
    let mut asked: BTreeMap<EdgeId, bool> = BTreeMap::new();
    while let Some(face) = open.pop() {
        for e in edges_of(b, face)? {
            let close = if let Some(&close) = asked.get(&e) {
                close
            } else {
                let at = points(k, b, e)?;
                let close = lines.iter().any(|l| distance(&at, l) <= NEAR * reach);
                asked.insert(e, close);
                close
            };
            if close {
                for next in edge::faces(b, e, None)? {
                    if seen.insert(next) {
                        open.push(next);
                    }
                }
            }
        }
    }
    let mut sets: Vec<Set> = Vec::new();
    let mut done = beside.clone();
    for &face in &seen {
        if done.contains(&face) {
            continue;
        }
        let set = set_of(k, b, face, &beside)?;
        done.insert(face);
        if let Some(set) = set {
            done.extend(set.faces.iter().copied());
            // one flat or curved side of a block ends at falling edges all round too: a hole closes
            if direction(k, b, &set)?.is_some() {
                sets.push(set);
            }
        }
    }
    let mut out = Vec::new();
    for set in widened(k, b, sets, &beside)? {
        // a set that can't be cut is no hole this can answer for
        if let Ok(Some(hole)) = hole(k, b, set, &lines, reach) {
            out.push(hole);
        }
    }
    Ok(out)
}

/// `sets` with the narrower holes in the floors and steps of each joined to it: sets that meet at an
/// edge and run along one direction.
fn widened(
    k: &Kernel,
    b: &mut Brep,
    sets: Vec<Set>,
    beside: &BTreeSet<FaceId>,
) -> Result<Vec<Set>> {
    let mut out: Vec<Set> = Vec::new();
    for mut set in sets {
        if out
            .iter()
            .any(|s| s.faces.iter().any(|f| set.faces.contains(f)))
        {
            continue;
        }
        let mut open: Vec<EdgeId> = set.rim.iter().copied().collect();
        while let Some(e) = open.pop() {
            for next in edge::faces(b, e, None)? {
                if set.faces.contains(&next) || set.faces.len() > MOST_FACES {
                    continue;
                }
                let Some(more) = set_of(k, b, next, beside)? else {
                    continue;
                };
                let along = (direction(k, b, &set)?, direction(k, b, &more)?);
                let one = matches!(along, (Some(p), Some(q)) if p.cross(q).length() <= SQUARE);
                if one {
                    open.extend(more.rim.iter().copied());
                    set.faces.extend(more.faces);
                    set.rim.extend(more.rim);
                    let mut ends = BTreeSet::new();
                    for &e in &set.rim {
                        if edge::faces(b, e, None)?
                            .iter()
                            .any(|f| !set.faces.contains(f))
                        {
                            ends.insert(e);
                        }
                    }
                    set.rim = ends;
                }
            }
        }
        out.push(set);
    }
    Ok(out)
}
