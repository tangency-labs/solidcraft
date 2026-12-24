//! Not upstream: the last piece of a round, wholly inside the wall of the plane its round ends
//! on, taken out of an inset with the piece before it mated to that plane (solidcraft#38694).
//!
//! Upstream: none (solidcore-native).
//!
//! **The event.** A corner in a variable round's radius parts the round into pieces, at a dip
//! with the ball's own zone between them (`touching_at_ball_zone`). Where the corner stands
//! nearer to the plane E the round ends on than the wall is thick, E' passes the whole last piece
//! S' and the zone: neither bounds the cavity, and the piece before them, R', meets E' as if the
//! round had no corner there. Offset all the same, the edges of S along the round move past each
//! other and turn round.
//!
//! **How it is decided.** A point of S at depth `h` under E, with outward normal `n`, moves to the
//! depth `h + d n·e` (`e` the outward normal of E, `d` the wall), and lies beyond E' where
//! `h < d (1 - n·e)`. For a radius that runs straight between its corners, S is rolled out by balls
//! whose contacts keep one angle to the round's direction: `n·e` is one number all over S and `h`
//! is greatest on its edge with the zone or with R. On the zone, a ball of centre depth `c` and
//! radius `r`, `h = c - r n·e`, and the rule reads `c < d + (r - d) n·e`, which is linear in `n·e`
//! and so holds between the zone's edges where it holds on both. It is read at points of all the
//! edges of S and of the zone, with a margin of [`CLEAR`] tolerances.
//!
//! **A corner on E' itself** (solidcraft#39525). With the corner's ball at the depth `d`, the two
//! points where it touches the walls come to lie on E', and S goes alone:
//! - a dip: the rule for S reads `0 < (r - d) n·e`, which holds but at those two points. The zone
//!   is passed by half (E' runs through the ball's centre), and that half is what E' is mated to;
//! - no zone: R' and S' run on to their crease (`crease_reach`). Where that lies beyond E' or on
//!   it, no more is left of S', and E' is mated to R'.
//!
//! S' kept is a face of no width along E': the faces round it could not be told apart by side, and
//! the hollow was added to the part instead of taken out.
//!
//! **What is built.** S and the zone join the executive's collapsed faces and get no offset. R'
//! and E' are mated across them, and the edges of the two walls along S, which close to the points
//! where those meet R' and E', are squeezed out as the ends of an eliminated strip are.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::collections::BTreeMap;

use super::consumed::{plane, Plane};
use super::eliminated_strip::neighbour;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edge;
use crate::topology::edgeuse::{p1 as eu, p2 as eu2};
use crate::topology::face::p2 as face;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

/// How many times the body's tolerance every point of the piece has to lie beyond the plane's
/// offset.
const CLEAR: f64 = 10.0;

/// How far a face's normal as evaluated may be from unit length to be one.
const UNIT: f64 = 1.0e-6;

/// The ends of rounds an inset passes, and what lies across them.
#[derive(Clone, Debug, Default)]
pub(super) struct RoundEnds {
    /// The faces left out: the last pieces and the zones beside them.
    pub(super) faces: Vec<FaceId>,
    /// For each use, on a face left out, of an edge a mated face has there: the other mated
    /// face's use across.
    pub(super) rails: BTreeMap<EdgeuseId, EdgeuseId>,
    /// For each use, on a last piece, of an edge along the round: at each of its vertices, the
    /// use of the mated face met on from there.
    pub(super) sides: BTreeMap<EdgeuseId, [(VertexId, EdgeuseId); 2]>,
}

/// One last piece: its edge on the plane, its edges along the round, and what is before it.
struct LastPiece {
    piece: FaceId,
    zone: Option<FaceId>,
    before: FaceId,
    /// The edge of `before` with the zone, or with the piece where there is none.
    inner: EdgeId,
    /// The piece's own edge away from the plane, with the zone or with `before`.
    rim: EdgeId,
    end: FaceId,
    outer: EdgeId,
    /// Each edge along the round, with its vertex away from the plane and the one on it.
    along: [(EdgeId, VertexId, VertexId); 2],
}

/// The edge uses of face `f`'s one loop; `None` for a face of more loops.
fn one_loop(b: &Brep, f: FaceId) -> Result<Option<Vec<EdgeuseId>>> {
    let Some(fu) = face::upward_faceuse(b, f)? else {
        return Ok(None);
    };
    match b.faceuse(fu)?.loopuses.as_slice() {
        &[lu] => Ok(Some(eu::loopuse_edgeuses(b, lu)?)),
        _ => Ok(None),
    }
}

/// The two vertices of edge `e`; `None` for a closed edge.
fn ends(b: &Brep, e: EdgeId) -> Result<Option<[VertexId; 2]>> {
    Ok(match (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) {
        (Some(v), Some(w)) if v != w => Some([v, w]),
        _ => None,
    })
}

/// Across edge `e` of `piece` onto face `g`: the ball's zone there, where `g` is one, then the
/// piece before it and that piece's edge.
fn before(b: &Brep, e: EdgeId, g: FaceId) -> Result<Option<(Option<FaceId>, FaceId, EdgeId)>> {
    let ball = matches!(
        b.face(g)?.surface.as_ref().map(Surface::kind),
        Some(SurfaceKind::BallPatch(_))
    );
    if !ball {
        return Ok(Some((None, g, e)));
    }
    let Some(uses) = one_loop(b, g)? else {
        return Ok(None);
    };
    if uses.len() != 2 {
        return Ok(None);
    }
    for u in uses {
        if let Some((other, f)) = neighbour(b, g, u)? {
            if other != e {
                return Ok(Some((Some(g), f, other)));
            }
        }
    }
    Ok(None)
}

/// Face `piece` read as the last piece of a round on a plane, none of the faces beside it in
/// `open`; `None` for any other face.
fn last_piece(
    k: &Kernel,
    b: &mut Brep,
    piece: FaceId,
    open: &[FaceId],
    tangency_degrees: f64,
) -> Result<Option<(LastPiece, Plane)>> {
    if open.contains(&piece) || plane(b, piece)?.is_some() {
        return Ok(None);
    }
    let Some(uses) = one_loop(b, piece)? else {
        return Ok(None);
    };
    let &[u0, u1, u2, u3] = uses.as_slice() else {
        return Ok(None);
    };
    for [outer, left, inner, right] in [
        [u0, u1, u2, u3],
        [u1, u2, u3, u0],
        [u2, u3, u0, u1],
        [u3, u0, u1, u2],
    ] {
        let (Some((outer, end)), Some((inner, next))) =
            (neighbour(b, piece, outer)?, neighbour(b, piece, inner)?)
        else {
            continue;
        };
        let Some(at) = plane(b, end)? else {
            continue;
        };
        let rim = inner;
        let Some((zone, before, first)) = before(b, rim, next)? else {
            continue;
        };
        if before == piece || before == end || plane(b, before)?.is_some() {
            continue;
        }
        if [end, before].iter().any(|f| open.contains(f)) || face_edges(b, before)?.contains(&outer)
        {
            continue;
        }
        let (Some(on_plane), Some(off_plane)) = (ends(b, outer)?, ends(b, inner)?) else {
            continue;
        };
        let mut along = Vec::new();
        for u in [left, right] {
            let Some((e, wall)) = neighbour(b, piece, u)? else {
                break;
            };
            if open.contains(&wall)
                || [piece, before, end].contains(&wall)
                || Some(wall) == zone
                || !eu2::is_tangent_sector(k, b, u, tangency_degrees, false, true)?
            {
                break;
            }
            let Some([v, w]) = ends(b, e)? else {
                break;
            };
            let (near, far) = if on_plane.contains(&v) {
                (w, v)
            } else {
                (v, w)
            };
            if !on_plane.contains(&far) || !off_plane.contains(&near) {
                break;
            }
            // nothing else may stand at the piece's corners
            let known = [Some(piece), Some(before), Some(end), Some(wall), zone];
            let mut others = vertex::faces(b, far)?;
            others.extend(vertex::faces(b, near)?);
            if others.iter().any(|f| !known.contains(&Some(*f))) {
                break;
            }
            along.push((e, near, far));
        }
        if let &[left, right] = along.as_slice() {
            let found = LastPiece {
                piece,
                zone,
                before,
                inner: first,
                rim,
                end,
                outer,
                along: [left, right],
            };
            return Ok(Some((found, at)));
        }
    }
    Ok(None)
}

/// How far the offsets of `faces` reach in past the offset of the plane `end` by `wall`, at most,
/// at points of their edges (see the module's documentation): negative where the plane's offset
/// passes them all. `None` where a point cannot be read.
fn reach(
    k: &Kernel,
    b: &mut Brep,
    faces: impl IntoIterator<Item = FaceId>,
    end: Plane,
    wall: f64,
) -> Result<Option<f64>> {
    let mut most = f64::NEG_INFINITY;
    for f in faces {
        let Some(outside) = face::outer_faceuse(b, f)? else {
            return Ok(None);
        };
        let mut uses = Vec::new();
        for lu in b.faceuse(outside)?.loopuses.clone() {
            uses.extend(eu::loopuse_edgeuses(b, lu)?);
        }
        for u in uses {
            let Some(e) = eu::edge(b, u)? else {
                return Ok(None);
            };
            let span = edge::interval(b, e)?;
            for part in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let at = eu2::binormal_ignoring_status(k, b, u, span.evaluate(part), false)?;
                let n = at.face_normal;
                // (where the evaluation fails, its values are out of all bounds)
                let unit = (at.face_normal.length() - 1.0).abs() <= UNIT;
                if !unit {
                    return Ok(None);
                }
                let depth = (end.origin - at.point).dot(end.normal);
                most = most.max(depth + wall * n.dot(end.normal) - wall);
            }
        }
    }
    Ok(Some(most))
}

/// Whether the corner of the radius stands on the plane's offset by `wall`: the two points where
/// the corner's ball touches the walls, the piece's vertices away from the plane, lie at that depth.
fn stands_on(b: &Brep, last: &LastPiece, end: Plane, wall: f64) -> Result<bool> {
    for (_, near, _) in last.along {
        let depth = (end.origin - b.vertex(near)?.point).dot(end.normal);
        let off = (depth - wall).abs() <= b.tolerance();
        if !off {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The most by which the crease of the piece's offset with the offset of what is before it stands
/// in from the plane's offset, at points of their common edge. Where the two outward normals there
/// are `n` and `m`, a point at depth `h` goes to the depth `h + d (n + m)·e / (1 + n·m)`, on both
/// moved tangent planes. `None` where a point cannot be read.
fn crease_reach(
    k: &Kernel,
    b: &mut Brep,
    last: &LastPiece,
    end: Plane,
    wall: f64,
) -> Result<Option<f64>> {
    let mut sides = Vec::new();
    for f in [last.piece, last.before] {
        let outside = face::outer_faceuse(b, f)?;
        let mut on = None;
        for u in edge::edgeuses(b, last.rim, None, None)? {
            if outside.is_some() && eu::faceuse(b, u)? == outside {
                on = Some(u);
            }
        }
        let Some(u) = on else {
            return Ok(None);
        };
        sides.push(u);
    }
    let span = edge::interval(b, last.rim)?;
    let mut most = f64::NEG_INFINITY;
    for part in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let mut read = Vec::new();
        for &u in &sides {
            read.push(eu2::binormal_ignoring_status(
                k,
                b,
                u,
                span.evaluate(part),
                false,
            )?);
        }
        let [one, other] = read.as_slice() else {
            return Ok(None);
        };
        let (n, m) = (one.face_normal, other.face_normal);
        let smooth =
            (n.length() - 1.0).abs() <= UNIT && (m.length() - 1.0).abs() <= UNIT && n.dot(m) > 0.0;
        if !smooth {
            return Ok(None);
        }
        let depth = (end.origin - one.point).dot(end.normal);
        most = most.max(depth + wall * (n + m).dot(end.normal) / (1.0 + n.dot(m)) - wall);
    }
    Ok(Some(most))
}

/// What of the round's end `last` an inset by `wall` leaves out: the piece and its zone where the
/// plane's offset passes both; the piece alone where the corner stands on that offset (a zone is
/// then what is before the piece); `None` where neither goes whole.
fn left_out(
    k: &Kernel,
    b: &mut Brep,
    last: LastPiece,
    end: Plane,
    wall: f64,
) -> Result<Option<LastPiece>> {
    let both = [Some(last.piece), last.zone].into_iter().flatten();
    let Some(past) = reach(k, b, both, end, wall)? else {
        return Ok(None);
    };
    if past <= -CLEAR * b.tolerance() {
        return Ok(Some(last));
    }
    if !stands_on(b, &last, end, wall)? {
        return Ok(None);
    }
    let alone = LastPiece {
        zone: None,
        before: last.zone.unwrap_or(last.before),
        inner: last.rim,
        ..last
    };
    let mut most = reach(k, b, [alone.piece], end, wall)?;
    if last.zone.is_none() {
        // (no zone: the two offsets run on to their crease)
        let crease = crease_reach(k, b, &alone, end, wall)?;
        most = most.zip(crease).map(|(a, c)| a.max(c));
    }
    let within = b.tolerance();
    Ok(most.filter(|&m| m <= within).map(|_| alone))
}

impl RoundEnds {
    /// Finds the ends of rounds of `b` that an inset by `wall` passes, the faces `open` staying
    /// where they are.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, the tangency test and the evaluations.
    pub(super) fn find(
        k: &Kernel,
        b: &mut Brep,
        wall: f64,
        open: &[FaceId],
        tangency_degrees: f64,
    ) -> Result<Self> {
        let mut found = Vec::new();
        for f in crate::topology::brep::p1::faces(b, None)? {
            k.check_cancelled("offset::offset_executive::round_end")?;
            if let Some((last, end)) = last_piece(k, b, f, open, tangency_degrees)? {
                found.extend(left_out(k, b, last, end, wall)?);
            }
        }
        let gone: Vec<FaceId> = found
            .iter()
            .flat_map(|l| [Some(l.piece), l.zone])
            .flatten()
            .collect();
        let mut all = Self::default();
        for last in &found {
            // two pieces that go beside each other are not decided here
            if gone.contains(&last.before) {
                continue;
            }
            all.add(b, last)?;
        }
        Ok(all)
    }

    fn add(&mut self, b: &Brep, last: &LastPiece) -> Result<()> {
        // both sides of the faces, the material's and the void's, each with uses of its own
        let mut sides = Vec::new();
        let (one, other) = face::faceuses(b, last.piece)?;
        for fu in [one, other].into_iter().flatten() {
            sides.push(b.faceuse(fu)?.shell);
        }
        let &[Some(one), Some(other)] = sides.as_slice() else {
            return Ok(());
        };
        if one == other {
            return Ok(());
        }
        let mut rails = Vec::new();
        let mut along = Vec::new();
        for shell in [one, other] {
            let of = |e: EdgeId, f: FaceId| -> Result<Option<EdgeuseId>> {
                for u in edge::edgeuses(b, e, None, None)? {
                    let Some(fu) = eu::faceuse(b, u)? else {
                        continue;
                    };
                    let fu = b.faceuse(fu)?;
                    if fu.face == Some(f) && fu.shell == Some(shell) {
                        return Ok(Some(u));
                    }
                }
                Ok(None)
            };
            let inside = last.zone.unwrap_or(last.piece);
            let (Some(on_end), Some(on_before), Some(from_end), Some(from_before)) = (
                of(last.outer, last.end)?,
                of(last.inner, last.before)?,
                of(last.outer, last.piece)?,
                of(last.inner, inside)?,
            ) else {
                return Ok(());
            };
            rails.push((from_end, on_before));
            rails.push((from_before, on_end));
            for (e, near, far) in last.along {
                let Some(u) = of(e, last.piece)? else {
                    return Ok(());
                };
                along.push((u, [(near, on_end), (far, on_before)]));
            }
        }
        self.rails.extend(rails);
        self.sides.extend(along);
        self.faces.push(last.piece);
        self.faces.extend(last.zone);
        Ok(())
    }

    /// The use across from `edgeuse`, one of an edge along a last piece, seen from `from`, one of
    /// that edge's vertices or a vertex by it.
    pub(super) fn across_side(
        &self,
        b: &Brep,
        edgeuse: EdgeuseId,
        from: Option<VertexId>,
    ) -> Result<Option<EdgeuseId>> {
        let (Some(&[(v, over_v), (w, over_w)]), Some(from)) = (self.sides.get(&edgeuse), from)
        else {
            return Ok(None);
        };
        let from = b.vertex(from)?.point;
        let nearer = b.vertex(v)?.point.distance(from) <= b.vertex(w)?.point.distance(from);
        Ok(Some(if nearer { over_v } else { over_w }))
    }
}
