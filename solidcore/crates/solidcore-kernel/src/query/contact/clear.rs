//! Not upstream: solids proved clear of each other by their faces' pieces, where their boxes
//! along the axes overlap (twisted ribs round a core).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`Clearance`], [`proved_clear`] | none |
//!
//! **The proof.** Every face of a body is cut into the pieces of
//! [`crate::query::distance_bound`], each with a box that holds it, about one point common to all
//! the bodies compared. A face starts as one box round all its pieces, halved until each holds one:
//! a spline face can have thousands of pieces, too many to pair each with each. A pair of boxes, one
//! of each body, or of pieces' hulls, that is proved farther apart than the margin is done with; the
//! larger of any other pair is halved, or a piece cut in four, and a quarter proved off its face
//! ([`super::piece_on_face`]) is dropped. When no pair is left, the two boundaries lie farther apart
//! than the margin. The solids then share nothing unless one lies inside the other, which a point of
//! each shell classified in the other body tells ([`super::point_in`]). A body with a cavity is
//! proved clear of nothing: another could lie in the cavity, where no region of its own is outside.
//!
//! No witness of a contact is looked for, unlike [`super::meets`]: a pair still open after
//! [`DEEPEST`] cuts of both pieces ends the proof, which two bodies that touch reach in a few
//! dozen pairs, as the newest pair is cut first. The pieces of a body are kept, so a body compared
//! with several others is cut, and its pieces classified, once.
//!
//! "Not proved" says nothing: the caller then does what it did without the proof.
//!
//! Deviations: none (no upstream counterpart). No recursion: the pairs wait on a stack.

use super::{boxes_apart, pair_lower, piece_on_face, point_in, Containment, Prepared, Projection};
use crate::geom::tol::zone_tol3d;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::query::distance_bound::Piece;
use crate::topology::{edge, topology_traverser, vertex, Brep};
use crate::Result;

const OP: &str = "query::contact::clear::proved_clear";

/// The cuts after which a pair of pieces still open ends the proof: pieces a 64th of their
/// patch wide, so bodies much nearer each other than that are left to the boolean.
const DEEPEST: usize = 6;

/// A piece of a face, or several of them held by one box.
struct Node {
    /// `None` for several.
    piece: Option<Piece>,
    bounds: Bounds,
    /// The largest side of its box.
    size: f64,
    /// Its parts' places in the face's list (a piece's quarters that may lie on the face, or the
    /// halves of several pieces), `None` until a piece is cut.
    parts: Option<Vec<usize>>,
}

/// The least and the greatest corner of a box.
type Bounds = ([f64; 3], [f64; 3]);

/// A solid made ready to be compared with others: a copy of it, its faces' pieces as far as they
/// have been cut, and how far its tolerances reach past its faces' surfaces.
pub(crate) struct Clearance {
    brep: Brep,
    prepared: Prepared,
    /// For each prepared face its pieces and the boxes that hold several, and the place of the box
    /// of the whole face.
    faces: Vec<(Vec<Node>, usize)>,
    reach: f64,
    /// Whether it is one piece (one solid region).
    single: bool,
}

/// The sides of a box.
fn sides((lo, hi): &Bounds) -> [f64; 3] {
    let ([x0, y0, z0], [x1, y1, z1]) = (lo, hi);
    [x1 - x0, y1 - y0, z1 - z0]
}

impl Node {
    fn of(piece: Piece) -> Result<Self> {
        let bounds = piece.widened_box()?;
        Ok(Self::new(Some(piece), bounds, None))
    }

    fn new(piece: Option<Piece>, bounds: Bounds, parts: Option<Vec<usize>>) -> Self {
        Self {
            piece,
            bounds,
            size: sides(&bounds).into_iter().fold(0.0_f64, f64::max),
            parts,
        }
    }

    /// Whether it is cut no further: a piece cut [`DEEPEST`] times.
    fn deepest(&self) -> bool {
        self.piece.as_ref().is_some_and(|p| p.depth >= DEEPEST)
    }
}

/// Adds to `nodes`, a face's pieces, the boxes that hold several of them, each halved across its
/// longest side: the place of the box of all of them, `None` without a piece.
fn grouped(nodes: &mut Vec<Node>) -> Option<usize> {
    let mut order: Vec<usize> = (0..nodes.len()).collect();
    let mut root = None;
    let mut open = vec![(0, order.len(), None::<usize>)];
    while let Some((from, to, holder)) = open.pop() {
        let part = order.get_mut(from..to)?;
        let at = match part {
            [] => return None,
            [only] => *only,
            _ => {
                let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
                for (l, h) in part.iter().filter_map(|i| nodes.get(*i)).map(|n| n.bounds) {
                    for (to, from) in lo.iter_mut().zip(l) {
                        *to = to.min(from);
                    }
                    for (to, from) in hi.iter_mut().zip(h) {
                        *to = to.max(from);
                    }
                }
                let [x, y, z] = sides(&(lo, hi));
                let axis = if x >= y && x >= z {
                    0
                } else if y >= z {
                    1
                } else {
                    2
                };
                // (twice the middle of a piece's box along the longest side)
                let middle = |i: &usize| {
                    nodes.get(*i).map_or(0.0, |n| {
                        n.bounds.0.get(axis).copied().unwrap_or(0.0)
                            + n.bounds.1.get(axis).copied().unwrap_or(0.0)
                    })
                };
                part.sort_by(|a, b| middle(a).total_cmp(&middle(b)));
                let half = from + (to - from) / 2;
                let at = nodes.len();
                nodes.push(Node::new(None, (lo, hi), Some(Vec::new())));
                open.push((from, half, Some(at)));
                open.push((half, to, Some(at)));
                at
            }
        };
        match holder.and_then(|h| nodes.get_mut(h)) {
            Some(node) => node.parts.get_or_insert_with(Vec::new).push(at),
            None => root = Some(at),
        }
    }
    root
}

impl Clearance {
    /// `b`, a closed manifold solid, made ready about `origin`; `None` for a body with a cavity
    /// (a solid region of several shells), no solid region, or a face without a piece: nothing would
    /// be compared for that face, so nothing is proved with it.
    ///
    /// # Errors
    ///
    /// Those of the copy, the pieces ([`Prepared::new`]) and the topology queries.
    pub(crate) fn of(k: &Kernel, b: &Brep, origin: Point3) -> Result<Option<Self>> {
        let infinite = b.infinite_region();
        let mut lumps = 0_usize;
        for (id, region) in b.regions().iter() {
            if Some(id) == infinite {
                continue;
            }
            if region.get_shells(None, |_, _| Ok(false))?.len() != 1 {
                return Ok(None);
            }
            lumps += 1;
        }
        if lumps == 0 {
            return Ok(None);
        }
        // twice the largest tolerance, as `proved_face_box` grows a face's box by
        let mut tolerance = 0.0_f64;
        for &f in b.face_list() {
            tolerance = tolerance.max(b.face(f)?.tolerance);
            for e in topology_traverser::face_edges(b, f)? {
                tolerance = tolerance.max(edge::tolerance(b, e)?);
            }
        }
        for &v in b.vertex_list() {
            tolerance = tolerance.max(vertex::tolerance(b, v)?);
        }
        // a copy: classifying a piece makes a face's missing trims
        let brep = b.clone_standing_for_self_keeping_definitions()?;
        let prepared = Prepared::new(k, &brep, origin)?;
        let mut faces = Vec::new();
        for face in &prepared.faces {
            let nodes = face.pieces.iter().cloned().map(Node::of);
            let mut nodes = nodes.collect::<Result<Vec<_>>>()?;
            let Some(whole) = grouped(&mut nodes) else {
                return Ok(None);
            };
            faces.push((nodes, whole));
        }
        Ok(Some(Self {
            brep,
            prepared,
            faces,
            reach: zone_tol3d(k, 2.0 * tolerance),
            single: lumps == 1,
        }))
    }

    /// The parts of `at` of face `face`: a piece's quarters that may lie on the face, made on first
    /// use, or the halves of several pieces. `None` where there is no such part: not the same as no
    /// part left on the face, which leaves nothing to compare.
    fn parts(&mut self, k: &Kernel, face: usize, at: usize) -> Result<Option<Vec<usize>>> {
        let (Some((nodes, _)), Some(of)) =
            (self.faces.get_mut(face), self.prepared.faces.get(face))
        else {
            return Ok(None);
        };
        let Some(node) = nodes.get(at) else {
            return Ok(None);
        };
        if let Some(made) = &node.parts {
            return Ok(Some(made.clone()));
        }
        let Some(piece) = &node.piece else {
            return Ok(None);
        };
        let mut made = Vec::new();
        for piece in piece.quarters()? {
            if piece_on_face(k, &mut self.brep, of, &piece)? == Some(false) {
                continue;
            }
            made.push(nodes.len());
            nodes.push(Node::of(piece)?);
        }
        if let Some(node) = nodes.get_mut(at) {
            node.parts = Some(made.clone());
        }
        Ok(Some(made))
    }
}

/// Whether solids `a` and `b`, made ready about one point, are proved to share nothing and to lie
/// farther apart than `margin` and what their tolerances reach (module docs). `work` is how many
/// pairs of pieces may still be looked at, taken down by those that are; `false` once it is used up.
/// `neither_holds_the_other`: whether each body is known to have a point outside the other, so that
/// of two bodies of one piece neither lies inside the other. (Not whether their boxes hold each other:
/// a box may be larger than its body.)
///
/// # Errors
///
/// A cancellation; those of the pieces and the classifications.
pub(crate) fn proved_clear(
    k: &Kernel,
    a: &mut Clearance,
    b: &mut Clearance,
    margin: f64,
    neither_holds_the_other: bool,
    work: &mut usize,
) -> Result<bool> {
    let margin = margin + a.reach + b.reach;
    let mut open: Vec<([usize; 2], [usize; 2])> = Vec::new();
    for (fa, (_, whole_a)) in a.faces.iter().enumerate() {
        for (fb, (_, whole_b)) in b.faces.iter().enumerate() {
            // (no more of them than there is work left)
            if open.len() >= *work {
                *work = 0;
                return Ok(false);
            }
            open.push(([fa, *whole_a], [fb, *whole_b]));
        }
    }
    while let Some(([fa, x], [fb, y])) = open.pop() {
        k.check_cancelled(OP)?;
        let Some(left) = work.checked_sub(1) else {
            return Ok(false);
        };
        *work = left;
        let (Some(face_a), Some(face_b), Some(p), Some(q)) = (
            a.prepared.faces.get(fa),
            b.prepared.faces.get(fb),
            a.faces.get(fa).and_then(|(nodes, _)| nodes.get(x)),
            b.faces.get(fb).and_then(|(nodes, _)| nodes.get(y)),
        ) else {
            return Ok(false);
        };
        let slack = face_a.slack + face_b.slack;
        let apart = match (&p.piece, &q.piece) {
            (Some(p), Some(q)) => pair_lower(p, q, None, face_a, face_b)?,
            _ => boxes_apart(p.bounds, q.bounds),
        };
        if apart - slack > margin {
            continue;
        }
        // the larger is cut, or the other where that is cut as finely as it may be
        let (deep_a, deep_b) = (p.deepest(), q.deepest());
        if deep_a && deep_b {
            return Ok(false);
        }
        if deep_b || (!deep_a && p.size >= q.size) {
            let Some(parts) = a.parts(k, fa, x)? else {
                return Ok(false);
            };
            for x in parts {
                open.push(([fa, x], [fb, y]));
            }
        } else {
            let Some(parts) = b.parts(k, fb, y)? else {
                return Ok(false);
            };
            for y in parts {
                open.push(([fa, x], [fb, y]));
            }
        }
    }
    if a.single && b.single && neither_holds_the_other {
        return Ok(true);
    }
    let outside = |inner: Containment| matches!(inner, Containment::Outside);
    Ok(outside(point_in(
        k,
        &mut a.brep,
        &a.prepared,
        &b.brep,
        Projection::AtTrim,
    )?) && outside(point_in(
        k,
        &mut b.brep,
        &b.prepared,
        &a.brep,
        Projection::AtTrim,
    )?))
}
