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
//! `h < d (1 - n·e)`. That inequality is the wall only where the point is under E: a point on
//! the outward side has `h < 0`, which satisfies it without the wall holding the piece. For a
//! radius that runs straight between its corners, S is rolled out by balls
//! whose contacts keep one angle to the round's direction: `n·e` is one number all over S and `h`
//! is greatest on its edge with the zone or with R. On the zone, a ball of centre depth `c` and
//! radius `r`, `h = c - r n·e`, and the rule reads `c < d + (r - d) n·e`, which is linear in `n·e`
//! and so holds between the zone's edges where it holds on both. It is read at points of all the
//! edges of S and of the zone, with a margin of [`CLEAR`] tolerances.
//!
//! **At a crease** with the face before it (solidcraft#39522) the two offsets run on to the corner between them, or end
//! there: a point of the edge where S has the normal `n` and the face across it `m` moves by
//! `d (n + m) / (1 + n·m)` where both are flat, and that has to lie beyond E' as well. Where the two
//! go on smoothly it is `d n` again. Curved faces' offsets meet beside that corner, and the point where
//! they do is solved for ([`corner`]), so there it is that point that has to lie beyond.
//! `d n` is asked for beside it ([`beyond`]): the edge's own offset on S bounds S' where the corner is
//! not reached. So a foot under a wall that leans out keeps its inset, though every point of it
//! is within the wall of E: one 3 mm high, under a wall that leans out by 45 degrees, inset by 4 mm
//! still reaches 0.66 mm above E'. It is read as a last piece where it is parted in two or more
//! faces with one face above them all, as a strip is once `closing_strips` has split it. The face
//! above meets every part of such a foot at a crease, so the parts go together or not at all
//! ([`whole_feet`]): the rounded strip of a tube's side has a crease above it too, but the flat
//! sides beside it stay, and no part of that foot goes.
//!
//! **What is built.** S and the zone join the executive's collapsed faces and get no offset. R'
//! and E' are mated across them, and the edges of the two walls along S, which close to the points
//! where those meet R' and E', are squeezed out as the ends of an eliminated strip are.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::collections::{BTreeMap, BTreeSet};

use super::closing_strips::{self, Section};
use super::consumed::{plane, Plane};
use super::eliminated_strip::neighbour;
use super::p1::ignored_unless_defect;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edge;
use crate::topology::edgeuse::{p1 as eu, p2 as eu2, p3 as eu3};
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
    /// Whether a foot in parts ([`whole_feet`]) is among them. That it is passed is told at points of
    /// its edges, so the caller proves the wall of what comes out (#40645 review).
    pub(super) passed_a_foot: bool,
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
    /// The faces beside the piece that `before` meets at a crease ([`whole_feet`]).
    creased: Vec<FaceId>,
}

/// Those of `found` whose neighbours past a crease are among them too, on the same plane and under
/// the same face: the parts of one foot, which an inset passes as a whole. Where a side of the foot
/// stays, its inset bounds the cavity next to the parts left out, and they stay as well.
///
/// Each part that stays is asked once for the parts beside it, so a foot of many parts takes work in
/// proportion to them (#39522 review).
///
/// # Errors
///
/// A cancellation.
fn whole_feet(k: &Kernel, mut found: Vec<LastPiece>) -> Result<Vec<LastPiece>> {
    let part = |l: &LastPiece| (l.piece, l.before, l.end);
    let parts: BTreeSet<_> = found.iter().map(part).collect();
    // the parts that go only where the one named does
    let mut leaning: BTreeMap<_, Vec<_>> = BTreeMap::new();
    let mut stay = BTreeSet::new();
    let mut ask = Vec::new();
    for l in &found {
        for &f in &l.creased {
            let beside = (f, l.before, l.end);
            if parts.contains(&beside) {
                leaning.entry(beside).or_default().push(part(l));
            } else if stay.insert(part(l)) {
                ask.push(part(l));
            }
        }
    }
    while let Some(stays) = ask.pop() {
        k.check_cancelled("offset::offset_executive::round_end")?;
        for l in leaning.remove(&stays).unwrap_or_default() {
            if stay.insert(l) {
                ask.push(l);
            }
        }
    }
    found.retain(|l| !stay.contains(&part(l)));
    Ok(found)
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
        // (an open face stays where it is, whatever the plane's offset passes: an open zone too)
        if [Some(end), Some(before), zone]
            .iter()
            .flatten()
            .any(|f| open.contains(f))
            || face_edges(b, before)?.contains(&outer)
        {
            continue;
        }
        let (Some(on_plane), Some(off_plane)) = (ends(b, outer)?, ends(b, inner)?) else {
            continue;
        };
        let mut along = Vec::new();
        let mut creased = Vec::new();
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
            // the piece before is of the same round where it is smooth to the same wall; else the
            // two are parts of one foot
            if !smooth_at(k, b, before, wall, near, tangency_degrees)? {
                creased.push(wall);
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
                creased,
            };
            return Ok(Some((found, at)));
        }
    }
    Ok(None)
}

/// The point at `t` of the edge that `u` uses, and how far from it an inset by `wall` moves it: by the
/// normal of the face of `u`, and to the corner with the face of `across`, or by that normal again
/// without `across`. `None` where a normal cannot be read, or no corner is found: the two faces fold
/// back on each other, or their insets do not meet there.
///
/// The corner is solved for on the two surfaces themselves, in the plane across the edge
/// ([`closing_strips::corner`]), so it is right for faces of any kind (#40645 review: read off the two
/// curvatures at the edge, it was right for flat and round sections alone).
///
/// Pinned by `the_corner_of_two_curved_offsets_is_where_they_meet`.
fn corner(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    [u, across]: [Option<EdgeuseId>; 2],
    t: f64,
    wall: f64,
) -> Result<Option<(Point3, [Vec3; 2])>> {
    let mut read = |u: Option<EdgeuseId>| -> Result<Option<(Point3, Vec3, Point2)>> {
        let Some(u) = u else {
            return Ok(None);
        };
        // (a defect of the evaluation is no missing corner, #39522 review)
        let options = eu3::BinormalOptions::default();
        let read = eu3::evaluate_binormal(k, b, u, t, false, &options);
        let Some(at) = ignored_unless_defect(read)? else {
            return Ok(None);
        };
        let unit = (at.face_normal.length() - 1.0).abs() <= UNIT;
        Ok(unit.then_some((at.point, at.face_normal, at.uv)))
    };
    let Some((at, n, uv)) = read(u)? else {
        return Ok(None);
    };
    let (Some(u), Some(across)) = (u, across) else {
        return Ok(Some((at, [n * -wall; 2])));
    };
    let Some((_, m, other_uv)) = read(Some(across))? else {
        return Ok(None);
    };
    let (Some(one), Some(other)) = (eu::face(b, u)?, eu::face(b, across)?) else {
        return Ok(None);
    };
    if 1.0 + n.dot(m) <= FOLDED {
        return Ok(None);
    }
    let Some(curve) = edge::curve(b, e)?.cloned() else {
        return Ok(None);
    };
    let left = edge::interval(b, e)?.t_left_eval(t);
    let along = curve.evaluate(k, t, 1, left, true)?;
    let Some(Ok(along)) = along.get(1).map(|d| d.unitize()) else {
        return Ok(None);
    };
    let sides = (
        closing_strips::side(k, b, one)?,
        closing_strips::side(k, b, other)?,
    );
    let (Some(one), Some(other)) = sides else {
        return Ok(None);
    };
    let section = Section { through: at, along };
    let from = [uv, other_uv];
    let meet = closing_strips::corner(k, [&one, &other], from, section, wall, b.tolerance())?;
    Ok(meet.map(|p| (at, [n * -wall, p - at])))
}

/// Whether a point at `depth` under the plane lies beyond the plane's offset by `wall`, moved by each
/// of `moves`: how far the inset of the piece there, and its corner with the face beside it, go along
/// the plane's own normal. Both have to. A foot of radius 100 under a groove, both turned about its
/// axis, was left out by the corner of the two tangent planes where 0.17 mm of its inset by 3.34 still
/// bounds the cavity, and by the normal alone a foot goes that its corner keeps (#39522 review).
///
/// A point on the plane's outward side has a negative depth, which would meet the rule for every
/// wall though the wall does not hold the piece there: it is not beyond (#40697).
///
/// Pinned by `a_corner_leaves_out_no_piece_that_its_normal_keeps` and
/// `a_shell_keeps_a_g2_round_a_joined_box_does_not_hold`.
fn beyond(depth: f64, moves: [f64; 2], wall: f64, margin: f64) -> bool {
    // (a NaN is no proof)
    depth >= -margin
        && moves
            .into_iter()
            .all(|along| depth - along <= wall - margin)
}

/// Whether the plane's offset by `wall` passes the offsets of the whole piece and of its zone, up
/// to their corners with the faces beside them (see the module's documentation). `false` where a
/// point cannot be read.
///
/// The corners are asked for only at a foot, a piece that the face before it meets at a crease. The
/// last piece of a round runs on smoothly into the one before it, whose offset goes on from its own,
/// and at its ends and beside the walls a curvature often cannot be read: with the corners asked for
/// there, 36 of 116 shells of blocks with a varying round were refused that build without
/// (solidcraft#39522 review).
/// Pinned by `a_shell_whose_end_wall_holds_the_last_piece_of_a_round_builds` and
/// `a_shell_passes_the_last_piece_of_a_varying_round` (solidcore-ops).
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
            // which is to pass it, cuts it off there; and a piece that runs on smoothly into the
            // round before it goes by its normal alone
            let across = if last.creased.is_empty() || e == last.outer {
                None
            } else {
                eu::radial(b, u)?
            };
            let span = edge::interval(b, e)?;
            for part in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let t = span.evaluate(part);
                let Some((at, moves)) = corner(k, b, e, [Some(u), across], t, wall)? else {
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
        let found = whole_feet(k, found)?;
        let gone: Vec<FaceId> = found
            .iter()
            .flat_map(|l| [Some(l.piece), l.zone])
            .flatten()
            .collect();
        let mut all = Self {
            passed_a_foot: found.iter().any(|l| !l.creased.is_empty()),
            ..Self::default()
        };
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
    use super::{beyond, corner};
    use crate::boolean::api_brep::{boolean_difference, boolean_union};
    use crate::curve::curve::Curve;
    use crate::kernel::Kernel;
    use crate::math::{Point3, Vec3};
    use crate::nurbs::crv_fit::p1::ParamMethod;
    use crate::primitive::api_curve_ops::create_curve_interp_points;
    use crate::primitive::api_curves::create_line_segment;
    use crate::primitive::api_primitives::{create_box, create_cone};
    use crate::sweep::api_brep::create_linear_sweep;
    use crate::topology::edgeuse::p1 as eu;
    use crate::topology::face::p2 as face;
    use crate::topology::{edge, vertex, Brep, EdgeId};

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
        let moves = |wall: f64| [-wall * along(n), -wall * along(corner)];
        let depth = 5.0 / long;
        assert!(
            beyond(depth, [moves(3.34)[1]; 2], 3.34, margin),
            "the corner alone"
        );
        assert!(
            !beyond(depth, moves(3.34), 3.34, margin),
            "the foot has an inset"
        );
        assert!(beyond(depth, moves(5.5), 5.5, margin), "the foot has none");

        // tan(22.5 degrees)
        let lean = 2.0_f64.sqrt() - 1.0;
        assert!(beyond(3.0, [0.0; 2], 4.0, margin), "the normal alone");
        assert!(
            !beyond(3.0, [0.0, -4.0 * lean], 4.0, margin),
            "the corner is above"
        );
    }

    /// #39522 (review): the insets of two curved faces meet beside the corner of their tangent planes,
    /// on either side of it. Two bodies worked out by hand in the plane across the edge, each a wall
    /// `x = 0` (normal `(1, 0)`) with an arc of radius 5 that starts at its edge in the origin:
    /// - a groove, whose centre `(3, 4)` is outside, so its inset is the arc of radius `5 + d` about
    ///   it, and meets `x = -d` at `y = 4 - sqrt((5 + d)^2 - (3 + d)^2)`;
    /// - a bulge, whose centre `(-3, 4)` is inside, so its inset is the arc of radius `5 - d` about it,
    ///   and meets `x = -d` at `y = 4 - sqrt((5 - d)^2 - (3 - d)^2)`, up to `d = 4`.
    ///
    /// And a groove under a spline section (#40645 review), whose bend grows from the edge on: its
    /// inset's corner lies the wall from the wall and from the nearest point of the section, looked for
    /// over the whole of it, which the bend at the edge alone does not tell.
    #[test]
    fn the_corner_of_two_curved_offsets_is_where_they_meet() {
        let mut k = Kernel::default();
        let block = |k: &mut Kernel, top: f64| {
            create_box(k, Point3::new(-20.0, -20.0, 0.0), 20.0, 20.0 + top, 10.0).unwrap()
        };
        let round = |k: &mut Kernel, x: f64| {
            create_cone(k, Point3::new(x, 4.0, -1.0), 5.0, 5.0, 12.0).unwrap()
        };
        let solid = block(&mut k, 20.0);
        let drill = round(&mut k, 3.0);
        let mut groove = boolean_difference(&mut k, solid, drill).unwrap();
        let solid = block(&mut k, 0.0);
        let rod = create_cone(&mut k, Point3::new(-3.0, 4.0, 0.0), 5.0, 5.0, 10.0).unwrap();
        let mut bulge = boolean_union(&mut k, solid, rod).unwrap();

        let y_of =
            |k: &Kernel, b: &mut Brep, d: f64| corner_at_origin(k, b, d).map(|p| (p.x + d, p.y));
        for d in [0.5_f64, 2.1, 3.34, 3.9] {
            let want = [
                4.0 - ((5.0 + d) * (5.0 + d) - (3.0 + d) * (3.0 + d)).sqrt(),
                4.0 - ((5.0 - d) * (5.0 - d) - (3.0 - d) * (3.0 - d)).sqrt(),
            ];
            for (b, want) in [&mut groove, &mut bulge].into_iter().zip(want) {
                let (off, y) = y_of(&k, b, d).unwrap();
                assert!(
                    off.abs() < 1e-6 && (y - want).abs() < 1e-6,
                    "{d}: {y}, want {want}"
                );
            }
        }
        // past 4 the bulge's inset is too small to reach the wall's
        for d in [4.1, 4.9] {
            assert_eq!(y_of(&k, &mut bulge, d), None, "{d}");
        }

        // the section y = x / 2 - x^3 / 40 below x = 0, cut into a block
        let below = |x: f64| 0.5 * x - 0.025 * x * x * x;
        let through: Vec<Point3> = (0..=12)
            .map(|i| f64::from(i - 11))
            .map(|x| Point3::new(x, below(x), -1.0))
            .collect();
        let spline =
            Curve::from(create_curve_interp_points(&through, ParamMethod::ChordLength).unwrap());
        let (first, last) = (through[0], through[12]);
        let up = [Point3::new(1.0, 40.0, -1.0), Point3::new(-11.0, 40.0, -1.0)];
        let sides = [[last, up[0]], up, [up[1], first]];
        let sides = sides.map(|[p, q]| Curve::from(create_line_segment(p, q).unwrap()));
        let outline: Vec<Option<&Curve>> = core::iter::once(Some(&spline))
            .chain(sides.iter().map(Some))
            .collect();
        let z = Vec3::new(0.0, 0.0, 1.0);
        let cutter = create_linear_sweep(&mut k, &outline, z, 12.0, true).unwrap();
        let solid = block(&mut k, 20.0);
        let mut bent = boolean_difference(&mut k, solid, cutter).unwrap();
        for d in [0.5_f64, 1.5, 3.0] {
            let (off, y) = y_of(&k, &mut bent, d).unwrap();
            assert!(off.abs() < 1e-6, "{d}: {off} off the wall's inset");
            let nearest = (0..=100_000)
                .map(|i| -10.0 * f64::from(i) / 100_000.0)
                .map(|x| ((x + d) * (x + d) + (below(x) - y) * (below(x) - y)).sqrt())
                .fold(f64::INFINITY, f64::min);
            assert!(
                (nearest - d).abs() < 2e-3,
                "{d}: {nearest} from the section"
            );
        }
    }

    /// The corner of the insets by `wall` at the middle of the edge of `b` that stands on the origin.
    fn corner_at_origin(k: &Kernel, b: &mut Brep, wall: f64) -> Option<Point3> {
        let stands = |b: &Brep, e: EdgeId| {
            let (from, to) = edge::start_end_vertices(b, e).unwrap();
            [from, to].into_iter().flatten().all(|v| {
                let p = vertex::point(b, v).unwrap();
                p.x.abs() < 1e-6 && p.y.abs() < 1e-6
            })
        };
        let e = *b.edge_list().iter().find(|&&e| stands(b, e)).unwrap();
        let f = edge::faces(b, e, None).unwrap()[0];
        let outside = face::outer_faceuse(b, f).unwrap().unwrap();
        let loops = b.faceuse(outside).unwrap().loopuses.clone();
        let u = {
            let mut uses = loops
                .iter()
                .flat_map(|&lu| eu::loopuse_edgeuses(b, lu).unwrap());
            uses.find(|&u| eu::edge(b, u).unwrap() == Some(e)).unwrap()
        };
        let across = eu::radial(b, u).unwrap();
        let t = edge::interval(b, e).unwrap().mid();
        let found = corner(k, b, e, [Some(u), across], t, wall).unwrap();
        found.map(|(at, [_, by])| at + by)
    }
}
