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
//! **At a crease** (solidcraft#39522) the two offsets run on to the corner between them, or end
//! there: a point of the edge where S has the normal `n` and the face across it `m` moves by
//! `d (n + m) / (1 + n·m)`, and that has to lie beyond E' as well. Where the two go on smoothly it
//! is `d n` again. That corner is the one of the two tangent planes: offsets of curved faces meet
//! beside it, so it only ever keeps a face, and none is left out by it that `d n` would keep
//! ([`beyond`]). So a foot under a wall that leans out keeps its inset, though every point of it
//! is within the wall of E: one 3 mm high, under a wall that leans out by 45 degrees, inset by 4 mm
//! still reaches 0.66 mm above E'. It is read as a last piece where it is parted in two or more
//! faces with one face above them all, as a strip is once `closing_strips` has split it.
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
use crate::math::{Point3, Vec3};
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

/// One plus the cosine between the normals of two faces that meet at an edge: down to here they
/// fold back on each other, and their offsets have no corner to read.
const FOLDED: f64 = 1.0e-6;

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

/// Whether `f` runs smoothly into `wall` along their edge at the vertex `at`. A face that only
/// crosses the round there is no piece of it: a tube's rounded side ends on its flat end, and
/// where that end stands out of another tube by less than the wall, the strip of the side between
/// them has all else a last piece has.
fn smooth_at(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    wall: FaceId,
    at: VertexId,
    tangency_degrees: f64,
) -> Result<bool> {
    let Some(fu) = face::upward_faceuse(b, f)? else {
        return Ok(false);
    };
    for lu in b.faceuse(fu)?.loopuses.clone() {
        for u in eu::loopuse_edgeuses(b, lu)? {
            let Some((e, across)) = neighbour(b, f, u)? else {
                continue;
            };
            if across == wall && ends(b, e)?.is_some_and(|both| both.contains(&at)) {
                return eu2::is_tangent_sector(k, b, u, tangency_degrees, false, true);
            }
        }
    }
    Ok(false)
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
        let Some((zone, before, first)) = before(b, inner, next)? else {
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
            // the piece before is of the same round: smooth to the same wall
            if !smooth_at(k, b, before, wall, near, tangency_degrees)? {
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
                end,
                outer,
                along: [left, right],
            };
            return Ok(Some((found, at)));
        }
    }
    Ok(None)
}

/// The point at `t` of the edge that `u` uses, the normal of the face of `u` there, and how far from
/// the point the offsets by 1 of the tangent planes of that face and of the one of `across` meet: the
/// normal again without `across`. `None` where a normal
/// cannot be read, or the two faces fold back on each other.
fn corner(
    k: &Kernel,
    b: &mut Brep,
    [u, across]: [Option<EdgeuseId>; 2],
    t: f64,
) -> Result<Option<(Point3, [Vec3; 2])>> {
    let mut read = |u: Option<EdgeuseId>| -> Result<Option<(Point3, Vec3)>> {
        let Some(u) = u else {
            return Ok(None);
        };
        let at = eu2::binormal_ignoring_status(k, b, u, t, false)?;
        // (where the evaluation fails, its values are out of all bounds)
        let unit = (at.face_normal.length() - 1.0).abs() <= UNIT;
        Ok(unit.then_some((at.point, at.face_normal)))
    };
    let Some((at, n)) = read(u)? else {
        return Ok(None);
    };
    if across.is_none() {
        return Ok(Some((at, [n, n])));
    }
    let Some((_, m)) = read(across)? else {
        return Ok(None);
    };
    let both = 1.0 + n.dot(m);
    Ok((both > FOLDED).then(|| (at, [n, (n + m) * (1.0 / both)])))
}

/// Whether a point at `depth` under the plane lies beyond the plane's offset by `wall`, moved by
/// `wall` times each of `moves`: how far the normal there and the corner beside it go along the
/// plane's own normal. Both have to: the corner of two curved offsets is not that of their tangent
/// planes. A foot of radius 100 under a groove, both turned about its axis, was left out by the corner
/// alone where 0.17 mm of its inset by 3.34 still bounds the cavity (#39522 review).
///
/// Pinned by `a_corner_leaves_out_no_piece_that_its_normal_keeps`.
fn beyond(depth: f64, moves: [f64; 2], wall: f64, margin: f64) -> bool {
    // (a NaN is no proof)
    moves
        .into_iter()
        .all(|along| depth + wall * along <= wall - margin)
}

/// Whether the plane's offset by `wall` passes the offsets of the whole piece and of its zone, up
/// to their corners with the faces beside them (see the module's documentation). `false` where a
/// point cannot be read.
fn passed(k: &Kernel, b: &mut Brep, last: &LastPiece, end: Plane, wall: f64) -> Result<bool> {
    let margin = CLEAR * b.tolerance();
    for f in [Some(last.piece), last.zone].into_iter().flatten() {
        let Some(outside) = face::outer_faceuse(b, f)? else {
            return Ok(false);
        };
        let mut uses = Vec::new();
        for lu in b.faceuse(outside)?.loopuses.clone() {
            uses.extend(eu::loopuse_edgeuses(b, lu)?);
        }
        for u in uses {
            let Some(e) = eu::edge(b, u)? else {
                return Ok(false);
            };
            // at its edge on the plane the piece has no corner of its own: the plane's offset,
            // which is to pass it, cuts it off there
            let across = if e == last.outer {
                None
            } else {
                eu::radial(b, u)?
            };
            let span = edge::interval(b, e)?;
            for part in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let Some((at, moves)) = corner(k, b, [Some(u), across], span.evaluate(part))?
                else {
                    return Ok(false);
                };
                let depth = (end.origin - at).dot(end.normal);
                let moves = moves.map(|m| m.dot(end.normal));
                if !beyond(depth, moves, wall, margin) {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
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
                if passed(k, b, &last, end, wall)? {
                    found.push(last);
                }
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

#[cfg(test)]
mod tests {
    use super::beyond;

    /// #39522 (review): the corner of two tangent planes leaves out no piece that the normal alone
    /// keeps. A cylinder of radius 100 stands on the plane `z = x / 50` and ends at `z = 3` in a groove
    /// of radius 5, turned about the same axis: its normal there leans up by 4 in 5, so the corner of
    /// the two tangent planes goes up by half the wall. At `x = -100` the edge is 5 above the plane.
    /// Inset by 3.34 the two surfaces meet at `z = 7 - sqrt(8.34^2 - 6.34^2)` = 1.5815, and the plane's
    /// inset is at 1.4075 there: the foot keeps a face, which the corner alone, at `z = 1.33`, took
    /// away. By 5.5 both have passed it. And a foot under a wall that leans out by 45 degrees, 3 high
    /// and inset by 4, passes by its normal alone, and is kept by its corner.
    #[test]
    fn a_corner_leaves_out_no_piece_that_its_normal_keeps() {
        let margin = 1e-4;
        let long = (1.0 + 0.02_f64 * 0.02).sqrt();
        let normal = [0.02 / long, 0.0, -1.0 / long];
        // the outward normal at x = -100, and the corner
        let (n, corner) = ([-1.0, 0.0, 0.0], [-1.0, 0.0, 0.5]);
        let along = |v: [f64; 3]| v.iter().zip(normal).map(|(a, b)| a * b).sum::<f64>();
        let moves = [along(n), along(corner)];
        let depth = 5.0 / long;
        assert!(
            beyond(depth, [moves[1]; 2], 3.34, margin),
            "the corner alone"
        );
        assert!(!beyond(depth, moves, 3.34, margin), "the foot has an inset");
        assert!(beyond(depth, moves, 5.5, margin), "the foot has none");

        // tan(22.5 degrees)
        let lean = 2.0_f64.sqrt() - 1.0;
        assert!(beyond(3.0, [0.0; 2], 4.0, margin), "the normal alone");
        assert!(
            !beyond(3.0, [0.0, lean], 4.0, margin),
            "the corner is above"
        );
    }
}
