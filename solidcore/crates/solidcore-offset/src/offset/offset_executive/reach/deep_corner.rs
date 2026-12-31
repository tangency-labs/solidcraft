//! How far a pocket's wall must be carried on below the pocket's floor, where a deeper pocket
//! beside it has a corner that its inset passes.
//!
//! Not upstream (solidcraft#41122). Two pockets with floors at different heights overlap, and a
//! corner c of the deeper one stands on the higher one's floor Q, just short of that pocket's
//! wall W. Two walls P1 and P2 of the deeper pocket meet there in an edge E, which runs from c
//! down to the deeper floor. In the inset that corner moves out by more than the wall (P1' and
//! P2' meet at a mitre), so it can pass W'. The cavity then ends at P1', W' and P2' in turn, all
//! the way down E: W' has to cut the other two below Q' as well, where the body has no wall W.
//!
//! There W' is a strip carried on past Q' (`crossing_loops`, `extend_walls_across`). It was one
//! wall wide, so where the deeper floor lies more than about one wall below Q the cut stopped
//! short of it: the cavity stayed open there and the shell was refused. The width found here
//! takes the strip past the lower end of the offset edge, where P1' and P2' meet the inset of
//! the faces E ends on.
//!
//! What W' cuts off is thicker than the wall that was asked for: c lies on W's open side, so W'
//! is farther than the wall from c, and what lies past W' farther still.
//!
//! Only planes are read, and only faces that are inset. The case is decided from the input's
//! planes. Nothing is changed where the corner's inset stays short of W', where the strip is wide
//! enough already, or where an edge of the floor turns round in the inset ([`turns_round`]).
//!
//! Bounds: no recursion; each floor's corners against its walls.

use super::super::consumed::{plane, Plane};
use super::super::eliminated_strip::neighbour;
use super::{corner_of, Tangent};
use crate::error::Result;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::topology::edgeuse::{p1 as eu, p3 as eu3};
use crate::topology::{edge, loopuse, vertex, Brep, EdgeuseId, FaceId, FaceuseId, VertexId};

/// An edge of a floor with the plane face beyond it.
struct Side {
    face: FaceId,
    plane: Plane,
    /// A point of the edge.
    at: Vec3,
    /// The direction in the floor out of it, across the edge.
    outward: Vec3,
    /// Whether the face is open: it stays where it is.
    open: bool,
}

/// `p` moved into the material by `d`.
fn moved(p: Plane, d: f64) -> Tangent {
    Tangent {
        point: p.origin - p.normal * d,
        normal: p.normal,
        raw: p.normal,
    }
}

/// The side of the floor `q` across `edgeuse`; `None` where the face there is not a plane, or
/// the edge has more than two faces.
fn side(
    k: &Kernel,
    b: &mut Brep,
    q: FaceId,
    edgeuse: EdgeuseId,
    open: &[FaceId],
) -> Result<Option<Side>> {
    let Some((e, face)) = neighbour(b, q, edgeuse)? else {
        return Ok(None);
    };
    let Some(plane) = plane(b, face)? else {
        return Ok(None);
    };
    let interval = edge::interval(b, e)?;
    let middle = 0.5 * (interval.min() + interval.max());
    let options = eu3::BinormalOptions::default();
    let own = eu3::evaluate_binormal(k, b, edgeuse, middle, false, &options)?;
    Ok(Some(Side {
        face,
        plane,
        at: own.point,
        outward: -own.binormal,
        open: open.contains(&face),
    }))
}

/// The lower end of the offset of the edge the walls `p1` and `p2` share at `c`: where their
/// insets meet the inset of the face or faces it ends on, the farthest from `c` if they are
/// several. `None` where they share no such edge or it ends on another kind of face.
fn offset_end(
    b: &Brep,
    c: VertexId,
    [p1, p2]: [&Side; 2],
    d: f64,
    open: &[FaceId],
    tangent_sine: f64,
) -> Result<Option<Vec3>> {
    let mut end = None;
    for e in vertex::edges(b, c, Some(p1.face))? {
        if edge::faces(b, e, None)?.contains(&p2.face) {
            end = edge::other_vertex(b, e, Some(c))?;
        }
    }
    let Some(end) = end.filter(|&v| v != c) else {
        return Ok(None);
    };
    let from = b.vertex(c)?.point;
    let mut farthest: Option<Vec3> = None;
    for f in vertex::faces(b, end)? {
        if f == p1.face || f == p2.face {
            continue;
        }
        let Some(foot) = plane(b, f)? else {
            return Ok(None);
        };
        let by = if open.contains(&f) { 0.0 } else { d };
        let (one, other) = (moved(p1.plane, d), moved(p2.plane, d));
        let Some(x) = corner_of(one, other, moved(foot, by), tangent_sine) else {
            return Ok(None);
        };
        if farthest.is_none_or(|y| (x - from).length() > (y - from).length()) {
            farthest = Some(x);
        }
    }
    Ok(farthest)
}

/// The walls beside the floor of `faceuse` that a corner of a deeper pocket passes in the inset
/// by `d`, each with the distance from its foot on the floor, down its own plane, to that
/// corner's lower end in the inset (module docs). From the foot of the wall's inset, which lies
/// lower, it reaches past that end. `open` are the faces that stay where they are.
///
/// # Errors
///
/// Those of [`eu3::evaluate_binormal`]; [`crate::error::SolidError::NotFound`] for a dangling id.
pub(in crate::offset) fn walls_past_deep_corners(
    k: &Kernel,
    b: &mut Brep,
    q: FaceId,
    faceuse: FaceuseId,
    d: f64,
    open: &[FaceId],
    tangent_sine: f64,
) -> Result<Vec<(FaceId, f64)>> {
    let Some(floor) = plane(b, q)? else {
        return Ok(Vec::new());
    };
    let (mut walls, mut corners) = (Vec::new(), Vec::new());
    for lu in eu::faceuse_loopuses(b, faceuse, false, None)? {
        let mut around: Vec<(EdgeuseId, Option<Side>)> = Vec::new();
        for edgeuse in loopuse::edgeuses(b, lu, None, None)? {
            around.push((edgeuse, side(k, b, q, edgeuse, open)?));
        }
        if turns_round(b, &around, moved(floor, d), d, tangent_sine)? {
            return Ok(Vec::new());
        }
        let mut down: Vec<(EdgeuseId, Option<Side>)> = Vec::new();
        for (edgeuse, found) in around {
            let found = found.filter(|s| !s.open);
            let steep = found
                .as_ref()
                .map_or(0.0, |s| s.plane.normal.dot(s.outward));
            if steep < -tangent_sine {
                walls.extend(found);
                down.push((edgeuse, None));
            } else {
                down.push((edgeuse, found.filter(|_| steep > tangent_sine)));
            }
        }
        corners.push(down);
    }
    let mut past: Vec<(FaceId, f64)> = Vec::new();
    if walls.is_empty() {
        return Ok(past);
    }
    let tolerance = b.tolerance();
    for down in &corners {
        for ((ua, a), (ub, c)) in down.iter().zip(down.iter().cycle().skip(1)) {
            let (Some(a), Some(c)) = (a, c) else {
                continue;
            };
            if a.face == c.face {
                continue;
            }
            let Some(at) = shared_vertex(b, *ua, *ub)? else {
                continue;
            };
            let (pa, pc) = (moved(a.plane, d), moved(c.plane, d));
            let Some(x) = corner_of(pa, pc, moved(floor, d), tangent_sine) else {
                continue;
            };
            let foot = b.vertex(at)?.point;
            let mut end = None;
            for w in &walls {
                let height = |x: Vec3| w.plane.normal.dot(x - w.plane.origin);
                if w.face == a.face
                    || w.face == c.face
                    || height(foot) <= tolerance
                    || height(x) >= -d - tolerance
                {
                    continue;
                }
                if end.is_none() {
                    end = Some(offset_end(b, at, [a, c], d, open, tangent_sine)?);
                }
                let Some(Some(y)) = end else {
                    continue;
                };
                // out of the wall across its foot on the floor, in its own plane
                let below = floor.normal - w.plane.normal * floor.normal.dot(w.plane.normal);
                let length = below.length();
                if length <= tangent_sine {
                    continue;
                }
                let reach = -below.dot(y - w.at) / length;
                if reach > 0.0 {
                    past.push((w.face, reach));
                }
            }
        }
    }
    Ok(past)
}

/// Whether an edge of the floor's loop `around` runs the other way in the inset by `d`, on the
/// floor's inset `floor`: its two ends, each where the insets of the edge's own side and the next
/// one meet, have passed each other. An edge with a side that is no plane is not asked.
///
/// The loop of the floor's inset is then not the floor's own outline any more, and the walls that
/// are carried on beside it can cut off what is no corner of a deeper pocket: a cavity closed
/// there can leave a wall that is too thin.
fn turns_round(
    b: &Brep,
    around: &[(EdgeuseId, Option<Side>)],
    floor: Tangent,
    d: f64,
    tangent_sine: f64,
) -> Result<bool> {
    let inset = |s: &Side| moved(s.plane, if s.open { 0.0 } else { d });
    // each corner between an edge and the next: where it is, and where it is in the inset
    let mut corners = Vec::new();
    for ((ua, a), (ub, c)) in around.iter().zip(around.iter().cycle().skip(1)) {
        let (Some(a), Some(c)) = (a, c) else {
            corners.push(None);
            continue;
        };
        let new = corner_of(inset(a), inset(c), floor, tangent_sine);
        corners.push(match (shared_vertex(b, *ua, *ub)?, new) {
            (Some(at), Some(new)) => Some((b.vertex(at)?.point, new)),
            _ => None,
        });
    }
    // the corner before an edge is the one after the edge before it
    let before = corners.iter().cycle().skip(corners.len().saturating_sub(1));
    Ok(before.zip(&corners).any(|(from, to)| {
        matches!((from, to), (Some((p, x)), Some((q, y))) if (*q - *p).dot(*y - *x) < 0.0)
    }))
}

/// The vertex that the consecutive edge uses `a` and `c` of a loop share.
fn shared_vertex(b: &Brep, a: EdgeuseId, c: EdgeuseId) -> Result<Option<VertexId>> {
    let ends = |u: EdgeuseId| -> Result<[Option<VertexId>; 2]> {
        let Some(e) = eu::edge(b, u)? else {
            return Ok([None; 2]);
        };
        let start = edge::vertex(b, e)?;
        Ok([start, edge::other_vertex(b, e, start)?])
    };
    let (of_a, of_c) = (ends(a)?, ends(c)?);
    Ok(of_a
        .into_iter()
        .flatten()
        .find(|v| of_c.contains(&Some(*v))))
}
