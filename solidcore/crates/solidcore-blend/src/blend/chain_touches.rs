//! (not upstream) A blend's chain through a vertex where a smooth edge only touches it, given a
//! vertex of its own there.
//!
//! Upstream: none (SolidCraft #41861). A pipe joined to a tank with a domed top so that the pipe
//! just touches the circle where the tank's wall runs on smoothly into the dome: the pipe's foot
//! `F` lies on the dome, and meets the circle `C` at one point. The Join gives both the vertex `V`
//! there, so the dome's outline passes through `V` twice, once along `F` and once along `C`.
//!
//! | Rust                      | What                                                          |
//! |---------------------------|---------------------------------------------------------------|
//! | [`touches_smooth_edges`]  | whether the picked edges pass such a vertex                   |
//! | [`split_smooth_touches`]  | each such vertex split in two, and the crease's other pieces  |
//!
//! **Why.** At `V` more edges meet than any corner kind builds, yet for the round it is no
//! corner: the faces it rolls on are the same before `V` and after it, and `C` is a smooth edge,
//! which a round's contact crosses anywhere else (the pipe a hair higher or lower builds). Only the
//! one vertex says that `F` and `C` belong together. Split into two at the one point, `F` closes in
//! its own vertex and `C` in its own: the topology of the pipe a hair higher, whose dome has two
//! outlines, with no geometry changed. The round covers the point, so `C`'s vertex goes with the
//! part of `C` under it.
//!
//! **The seam.** A sphere's seam that ends on the crease (it does at `V` where the pipe lies along
//! the seam's meridian) joins the two outlines into one that neither closes without. It only marks
//! where the surface's chart begins, so it is turned into the widest gap the crease leaves first
//! ([`crate::blend::chain_seams`]). The wall's seam, where it ends at `V`, is turned away too: the
//! round rolls onto the wall there and back.
//!
//! **What is split.** A vertex of a picked edge where exactly two ends of the crease meet (edges
//! between the picked edge's two faces) and every other edge is smooth or a seam, one of them
//! smooth. After the split the crease's two ends are on one vertex with no smooth edge, or the
//! split is not taken. A sharp edge that touches the chain is another matter (the round runs out
//! over it, or into it), and is left as it is.
//!
//! Not split either: a seam that crosses from the crease to the smooth edge beside `V`. With the
//! touch it cuts the dome into two faces of one sphere, so at `V` the crease lies between two
//! pairs of faces.
//!
//! **The crease's other pieces.** `V`, and a seam's end, cut `F` into pieces between the same two
//! faces, which only the kernel's vertices tell apart. With the split the pieces are one crease
//! that runs on smoothly, and a round of one piece alone has nowhere to end on it. So the pieces
//! that follow a picked edge over such vertices are named with it, for its size, and the chain's
//! own vertex of the touch is taken out. A seam's turn joins two pieces and cuts another, so a
//! piece's size is only known where all that are picked between the two faces are of one size.
//! Where two of them differ the chain is left as it is: a size would be lost without a word.

use std::collections::BTreeSet;

use crate::blend::chain_seams::{analytic_seam_in_gap, turn_seams, TurnedSeam};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::surface::surface::p2::SurfaceKind;
use crate::topology::brep::seam_turn::{join_split_ends, turn_seam_away, turned_by};
use crate::topology::brep::vertex_fans::split_kept_face_pinches;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// The faces beside `e`, in the order of their ids.
fn sides(b: &Brep, e: EdgeId) -> Result<BTreeSet<FaceId>> {
    Ok(edge::faces(b, e, None)?.into_iter().collect())
}

/// How many ends of `e` lie on `v`.
fn ends_on(b: &Brep, e: EdgeId, v: VertexId) -> Result<usize> {
    let (start, end) = edge::start_end_vertices(b, e)?;
    Ok(usize::from(start == Some(v)) + usize::from(end == Some(v)))
}

/// The edges at a vertex, as the crease between two faces sees them.
struct AtVertex {
    /// The crease's pieces that end there.
    crease: Vec<EdgeId>,
    /// How many of their ends do (a closed piece has two).
    ends: usize,
    /// The other edges that are no seams.
    others: Vec<EdgeId>,
}

/// The edges at `v`, for the crease between the faces `pair`.
fn at_vertex(b: &Brep, v: VertexId, pair: &BTreeSet<FaceId>) -> Result<AtVertex> {
    let mut at = AtVertex {
        crease: Vec::new(),
        ends: 0,
        others: Vec::new(),
    };
    for e in vertex::edges(b, v, None)? {
        if at.crease.contains(&e) || at.others.contains(&e) || vertex::is_seam_edge(b, e)? {
            continue;
        }
        if sides(b, e)? == *pair {
            at.ends += ends_on(b, e, v)?;
            at.crease.push(e);
        } else {
            at.others.push(e);
        }
    }
    Ok(at)
}

/// The vertices of `edges` to split (module docs), each with the faces of its crease.
fn smooth_touches(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    tangency_deg: f64,
) -> Result<Vec<(VertexId, BTreeSet<FaceId>)>> {
    let mut found: Vec<(VertexId, BTreeSet<FaceId>)> = Vec::new();
    for &e in edges {
        let pair = sides(b, e)?;
        if pair.len() != 2 {
            continue;
        }
        let (start, end) = edge::start_end_vertices(b, e)?;
        for v in [start, end].into_iter().flatten() {
            if found.iter().any(|(w, _)| *w == v) {
                continue;
            }
            let at = at_vertex(b, v, &pair)?;
            if at.ends != 2 || at.others.is_empty() {
                continue;
            }
            let mut smooth = true;
            for &other in &at.others {
                smooth = smooth && edge::is_tangent_edge(k, b, other, tangency_deg, false)?;
            }
            if smooth {
                found.push((v, pair.clone()));
            }
        }
    }
    Ok(found)
}

/// `edges` and the other pieces of their creases ([`other_pieces`]), each with the place among
/// `edges` of the one whose size it takes.
fn with_pieces(b: &Brep, edges: &[EdgeId]) -> Result<Vec<(EdgeId, usize)>> {
    let mut pieces = edges.iter().copied().zip(0..).collect();
    other_pieces(b, &mut pieces)?;
    Ok(pieces)
}

/// Whether one of `edges`, or of the other pieces of their creases, ends at a vertex that
/// [`split_smooth_touches`] would split: the chain
/// runs on there between the same two faces, and an edge smooth within `tangency_deg` degrees
/// touches it.
///
/// # Errors
///
/// Those of the topology queries and of the tangency test.
pub fn touches_smooth_edges(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    tangency_deg: f64,
) -> Result<bool> {
    let pieces: Vec<EdgeId> = with_pieces(b, edges)?.iter().map(|&(e, _)| e).collect();
    Ok(!smooth_touches(k, b, &pieces, tangency_deg)?.is_empty())
}

/// The chain once its touches are split.
#[derive(Debug, Clone)]
pub struct TouchesApart {
    /// The picked edges and the other pieces of their creases, each with the place among the
    /// picked edges of the one whose size it takes.
    pub edges: Vec<(EdgeId, usize)>,
    /// The seams turned away first, for [`seams_back`](crate::blend::chain_seams::seams_back).
    pub turned: Vec<TurnedSeam>,
}

/// Each vertex where a smooth edge touches the chain `edges` split in two (module docs), and the
/// chain then. `None`, `b` perhaps changed, where there is no such vertex, where one does not come
/// apart into the chain's and the smooth edges', or where two picked edges between the same two
/// faces are of different sizes (module docs). `same` tells whether the picked edges at two
/// places are of one size; without it no size is handed on, and no pieces are joined.
///
/// # Errors
///
/// Those of the topology queries, of the tangency test, of the turns and of the split.
pub fn split_smooth_touches(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    tangency_deg: f64,
    same: Option<&dyn Fn(usize, usize) -> bool>,
) -> Result<Option<TouchesApart>> {
    // (a turn that joins a picked edge to the piece it follows may keep the other one's id)
    let pieces = with_pieces(b, edges)?;
    let list: Vec<EdgeId> = pieces.iter().map(|&(e, _)| e).collect();
    let touches = smooth_touches(k, b, &list, tangency_deg)?;
    if touches.is_empty() {
        return Ok(None);
    }
    let pairs: Vec<BTreeSet<FaceId>> = edges.iter().map(|&e| sides(b, e)).collect::<Result<_>>()?;
    if let Some(same) = same {
        for (i, pair) in pairs.iter().enumerate() {
            if pairs
                .iter()
                .take(i)
                .zip(0..)
                .any(|(p, j)| p == pair && !same(i, j))
            {
                return Ok(None);
            }
        }
    }
    let mut faces: Vec<FaceId> = Vec::new();
    for (_, pair) in &touches {
        for &f in pair {
            if !faces.contains(&f) {
                faces.push(f);
            }
        }
    }
    let before = b.edge_list().to_vec();
    let turns = seams_on_crease(k, b, &faces, &touches)?;
    let mut turned = turn_seams(k, b, turns)?;
    turned.extend(seams_beyond(k, b, &touches)?);
    // the turn joins a crease's two edges at a vertex only the seam made, and cuts one it crosses
    let mut chain: Vec<(EdgeId, usize)> = Vec::new();
    for &e in b.edge_list() {
        let place = match pieces.iter().find(|(piece, _)| *piece == e) {
            Some(&(_, i)) => Some(i),
            None if before.contains(&e) => None,
            None => {
                let pair = sides(b, e)?;
                pairs.iter().position(|p| *p == pair)
            }
        };
        if let Some(i) = place {
            chain.push((e, i));
        }
    }
    let vertices = b.vertex_list().to_vec();
    split_kept_face_pinches(k, b, &faces, &mut |_, _, v, _| {
        Ok(touches.iter().any(|(w, _)| *w == v))
    })?;
    other_pieces(b, &mut chain)?;
    if same.is_some() {
        join_pieces(k, b, &mut chain, &vertices, &touches)?;
    }
    let list: Vec<EdgeId> = chain.iter().map(|&(e, _)| e).collect();
    if smooth_touches(k, b, &list, tangency_deg)?.is_empty() && !list.is_empty() {
        Ok(Some(TouchesApart {
            edges: chain,
            turned,
        }))
    } else {
        Ok(None)
    }
}

/// The chain's own vertex of each touch taken out once it has come apart, where both pieces that
/// end there are of `chain`: they are of one size, and one curve of two faces that nothing ends on
/// any more ([`join_split_ends`]), and the round of a chain that closes needs no vertex there. `vertices` are the body's before the split.
fn join_pieces(
    k: &mut Kernel,
    b: &mut Brep,
    chain: &mut Vec<(EdgeId, usize)>,
    vertices: &[VertexId],
    touches: &[(VertexId, BTreeSet<FaceId>)],
) -> Result<()> {
    let mut joins: Vec<(VertexId, FaceId, BTreeSet<FaceId>, usize)> = Vec::new();
    for &(e, i) in chain.iter() {
        let pair = sides(b, e)?;
        let Some(&f) = pair.first() else {
            continue;
        };
        let (start, end) = edge::start_end_vertices(b, e)?;
        for v in [start, end].into_iter().flatten() {
            let of_a_touch = !vertices.contains(&v) || touches.iter().any(|(w, _)| *w == v);
            if !of_a_touch || joins.iter().any(|(w, ..)| *w == v) {
                continue;
            }
            let both = at_vertex(b, v, &pair)?
                .crease
                .iter()
                .all(|&p| chain.iter().any(|&(q, _)| q == p));
            if both {
                joins.push((v, f, pair.clone(), i));
            }
        }
    }
    for (v, f, pair, i) in joins {
        let before = b.edge_list().to_vec();
        join_split_ends(k, b, f, &[v])?;
        chain.retain(|(e, _)| b.edge_list().contains(e));
        for &e in b.edge_list() {
            if !before.contains(&e) && sides(b, e)? == pair {
                chain.push((e, i));
            }
        }
    }
    Ok(())
}

/// The turns of the faces `faces` whose seam ends on the crease of one of `touches`, into the
/// widest gap the crease leaves on the face
/// ([`analytic_seam_in_gap`]). With its seam there, the face's outline runs along the seam from
/// the crease and back: neither the crease nor the smooth edge closes on the face's chart alone,
/// so the outline has no two loops to come apart into.
fn seams_on_crease(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    touches: &[(VertexId, BTreeSet<FaceId>)],
) -> Result<Vec<(FaceId, TurnedSeam)>> {
    let mut turns = Vec::new();
    for &f in faces {
        let mut crease: Vec<EdgeId> = Vec::new();
        for (v, pair) in touches {
            if !pair.contains(&f) {
                continue;
            }
            // only the face the smooth edge bounds too has the touch in its outline
            let mut shared = false;
            for e in at_vertex(b, *v, pair)?.others {
                shared = shared || sides(b, e)?.contains(&f);
            }
            if shared {
                let mut pieces: Vec<(EdgeId, usize)> = at_vertex(b, *v, pair)?
                    .crease
                    .into_iter()
                    .map(|e| (e, 0))
                    .collect();
                other_pieces(b, &mut pieces)?;
                for (e, _) in pieces {
                    if !crease.contains(&e) {
                        crease.push(e);
                    }
                }
            }
        }
        let mut seam_ends_on_it = false;
        for &e in &crease {
            let (start, end) = edge::start_end_vertices(b, e)?;
            for v in [start, end].into_iter().flatten() {
                for seam in vertex::edges(b, v, None)? {
                    seam_ends_on_it = seam_ends_on_it
                        || (vertex::is_seam_edge(b, seam)? && sides(b, seam)?.contains(&f));
                }
            }
        }
        if !seam_ends_on_it {
            continue;
        }
        let Some(was) = b.face(f)?.surface.clone() else {
            continue;
        };
        let mut tol = b.tolerance();
        for &e in &crease {
            tol = tol.max(edge::tolerance(b, e)?);
        }
        if let Some(gap) = analytic_seam_in_gap(k, b, f, &crease, tol)? {
            let (middle, by) = (gap.0, gap.1);
            // By whole degrees: the measured middle of a gap that is symmetric about the seam's
            // plane lies a hair (1e-8 radians) off half a turn, and the seam then ends as far
            // beside the point where the smooth edge's own curve has its halves joined.
            let position = match was.kind() {
                SurfaceKind::Sphere(sphere) => Some(*sphere.base().position()),
                SurfaceKind::Cone(cone) => Some(*cone.rev().position()),
                _ => None,
            };
            let turned = match position {
                Some(position) => turned_by(k, &was, &position, by.round().to_radians())?,
                None => middle,
            };
            turns.push((f, TurnedSeam { was, turned }));
        }
    }
    Ok(turns)
}

/// The seam of each cylinder beyond a smooth edge that ends at one of `touches` turned away from
/// it ([`turn_seam_away`]): the ball rolls over the smooth edge onto that face and back within
/// the round, where the seam would cut the piece rolled there in two.
fn seams_beyond(
    k: &mut Kernel,
    b: &mut Brep,
    touches: &[(VertexId, BTreeSet<FaceId>)],
) -> Result<Vec<TurnedSeam>> {
    let mut turned = Vec::new();
    for (v, pair) in touches {
        let mut beyond: Vec<FaceId> = Vec::new();
        for e in vertex::edges(b, *v, None)? {
            if vertex::is_seam_edge(b, e)? {
                beyond.extend(sides(b, e)?.difference(pair));
            }
        }
        let at = vertex::point(b, *v)?;
        for f in beyond {
            let Some(was) = b.face(f)?.surface.clone() else {
                continue;
            };
            if turn_seam_away(k, b, f, at)? {
                if let Some(now) = b.face(f)?.surface.clone() {
                    turned.push(TurnedSeam { was, turned: now });
                }
            }
        }
    }
    Ok(turned)
}

/// The pieces of the creases of the edges in `chain` that follow them over vertices where nothing
/// but seams ends beside the crease, added to it, each for the size of the one it follows.
fn other_pieces(b: &Brep, chain: &mut Vec<(EdgeId, usize)>) -> Result<()> {
    let mut follow = chain.clone();
    // each edge is followed once: it joins the list as it is found
    while let Some((e, i)) = follow.pop() {
        let pair = sides(b, e)?;
        if pair.len() != 2 {
            continue;
        }
        let (start, end) = edge::start_end_vertices(b, e)?;
        for v in [start, end].into_iter().flatten() {
            let at = at_vertex(b, v, &pair)?;
            if at.ends != 2 || !at.others.is_empty() {
                continue;
            }
            for next in at.crease {
                if !chain.iter().any(|(p, _)| *p == next) {
                    chain.push((next, i));
                    follow.push((next, i));
                }
            }
        }
    }
    Ok(())
}
