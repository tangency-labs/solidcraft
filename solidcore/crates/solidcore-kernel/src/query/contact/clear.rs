//! Not upstream: solids proved clear of each other by their faces' pieces, where their boxes
//! along the axes overlap (twisted ribs round a core).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`Clearance`], [`proved_clear`] | none |
//!
//! **The proof.** Every face of a body is cut into the pieces of
//! [`crate::query::distance_bound`], each with a box that holds it, about one point common to all
//! the bodies compared. A pair of pieces, one of each body, whose hulls are proved farther apart
//! than the margin is done with; the larger piece of any other pair is cut in four, and a quarter
//! proved off its face ([`super::piece_on_face`]) is dropped. When no pair is left, the two
//! boundaries lie farther apart than the margin. The solids then share nothing unless one lies
//! inside the other, which a point of each shell classified in the other body tells
//! ([`super::point_in`]). A body with a cavity is proved clear of nothing: another could lie in the
//! cavity, where no region of its own is outside.
//!
//! No witness of a contact is looked for, unlike [`super::meets`]: a pair still open after
//! [`DEEPEST`] cuts of both pieces ends the proof, which two bodies that touch reach in a few
//! dozen pairs, as the newest pair is cut first. The pieces of a body are kept, so a body compared
//! with several others is cut, and its pieces classified, once.
//!
//! "Not proved" says nothing: the caller then does what it did without the proof.
//!
//! Deviations: none (no upstream counterpart). No recursion: the pairs wait on a stack.

use super::{pair_lower, piece_on_face, point_in, Prepared};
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

/// A piece of a face and, once it is cut, its quarters that may lie on the face.
struct Node {
    piece: Piece,
    /// The largest side of its box.
    size: f64,
    /// Its quarters' places in the face's list, `None` until it is cut.
    quarters: Option<Vec<usize>>,
}

/// A solid made ready to be compared with others: a copy of it, its faces' pieces as far as they
/// have been cut, and how far its tolerances reach past its faces' surfaces.
pub(crate) struct Clearance {
    brep: Brep,
    prepared: Prepared,
    /// For each prepared face its pieces, and how many of them are its patches'.
    faces: Vec<(Vec<Node>, usize)>,
    reach: f64,
    /// Whether it is one piece (one solid region).
    single: bool,
}

/// The largest side of `piece`'s box.
fn size_of(piece: &Piece) -> Result<f64> {
    let (lo, hi) = piece.widened_box()?;
    Ok(lo
        .iter()
        .zip(&hi)
        .map(|(l, h)| h - l)
        .fold(0.0_f64, f64::max))
}

impl Node {
    fn of(piece: Piece) -> Result<Self> {
        Ok(Self {
            size: size_of(&piece)?,
            piece,
            quarters: None,
        })
    }
}

impl Clearance {
    /// `b`, a closed manifold solid, made ready about `origin`; `None` for a body with a cavity
    /// (a solid region of several shells) or no solid region.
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
            let nodes = nodes.collect::<Result<Vec<_>>>()?;
            let patches = nodes.len();
            faces.push((nodes, patches));
        }
        Ok(Some(Self {
            brep,
            prepared,
            faces,
            reach: zone_tol3d(k, 2.0 * tolerance),
            single: lumps == 1,
        }))
    }

    /// The quarters of piece `at` of face `face` that may lie on the face, made on first use.
    fn quarters(&mut self, k: &Kernel, face: usize, at: usize) -> Result<Vec<usize>> {
        let (Some((nodes, _)), Some(of)) =
            (self.faces.get_mut(face), self.prepared.faces.get(face))
        else {
            return Ok(Vec::new());
        };
        let Some(node) = nodes.get(at) else {
            return Ok(Vec::new());
        };
        if let Some(made) = &node.quarters {
            return Ok(made.clone());
        }
        let mut made = Vec::new();
        for piece in node.piece.quarters()? {
            if piece_on_face(k, &mut self.brep, of, &piece)? == Some(false) {
                continue;
            }
            made.push(nodes.len());
            nodes.push(Node::of(piece)?);
        }
        if let Some(node) = nodes.get_mut(at) {
            node.quarters = Some(made.clone());
        }
        Ok(made)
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
    for (fa, (_, pa)) in a.faces.iter().enumerate() {
        for (fb, (_, pb)) in b.faces.iter().enumerate() {
            for x in 0..*pa {
                for y in 0..*pb {
                    // (no more of them than there is work left)
                    if open.len() >= *work {
                        *work = 0;
                        return Ok(false);
                    }
                    open.push(([fa, x], [fb, y]));
                }
            }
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
        if pair_lower(&p.piece, &q.piece, None, face_a, face_b)? - slack > margin {
            continue;
        }
        // the larger is cut, or the other where that is cut as finely as it may be
        let (deep_a, deep_b) = (p.piece.depth >= DEEPEST, q.piece.depth >= DEEPEST);
        if deep_a && deep_b {
            return Ok(false);
        }
        if deep_b || (!deep_a && p.size >= q.size) {
            for x in a.quarters(k, fa, x)? {
                open.push(([fa, x], [fb, y]));
            }
        } else {
            for y in b.quarters(k, fb, y)? {
                open.push(([fa, x], [fb, y]));
            }
        }
    }
    if a.single && b.single && neither_holds_the_other {
        return Ok(true);
    }
    Ok(
        point_in(k, &mut a.brep, &a.prepared, &b.brep)? == Some(false)
            && point_in(k, &mut b.brep, &b.prepared, &a.brep)? == Some(false),
    )
}
