//! (not in the fork, solidcraft#38616) What a move of a surface body's faces leaves as it was.
//!
//! A solid's move is judged by the solid it must give back. A surface body has free edges
//! before the move and after, so nothing about the result alone tells a free edge that was there
//! from one where two faces came apart. The two shapes together do: a move takes the faces and
//! their edges elsewhere, but the same faces are joined into the same pieces, round the same
//! rims.
//!
//! - Two faces that come apart along an edge from rim to rim make one piece more, or one rim more
//!   or less.
//! - Two that come apart along an edge with an end inside the body leave a slit: the pieces and
//!   the rims are as many, the free edges two more.
//! - Where a moved face's free edge and its neighbour's no longer end in one point, the longer
//!   face gets a free edge of its own along the other: one more.
//!
//! An edge that closes to a point is one free edge fewer, and is let through. A move that closes
//! one and parts the free edges at another corner by as many keeps every count: its faces are
//! still joined along all they shared, and the longer one ends in a free edge along the other.
//!
//! The counts say nothing of a gap a join took into the tolerance of the vertex or edge it made, so
//! the largest of those tolerances is held too.

use std::collections::{BTreeMap, BTreeSet};

use crate::error::Result;
use crate::topology::brep::p1::{edges as brep_edges, faces as brep_faces, regions, vertices};
use crate::topology::edgeuse::p1::edge_is_lamina;
use crate::topology::{edge, vertex, Brep, FaceId, VertexId};

/// How many of the body's tolerances apart two ends may lie that a move joins as one: the offset
/// takes a corner it meets again within ten of its tolerances for the same corner.
const JOINED_WITHIN: f64 = 10.0;

/// How a surface body hangs together: counts of its topology, and how loosely it is joined.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SheetShape {
    /// Its faces.
    faces: usize,
    /// The pieces its faces are joined into across their shared edges.
    pieces: usize,
    /// The rims its free edges are joined into at their ends.
    rims: usize,
    /// Its free edges: those of one face, on one side.
    free_edges: usize,
    /// Its edges with no face, or with three faces or more.
    branches: usize,
    /// Whether some of its faces close round a region.
    closes: bool,
    /// The largest tolerance of its edges and vertices.
    loosest: f64,
    /// Its own tolerance.
    tolerance: f64,
}

impl SheetShape {
    /// The shape of `b`.
    ///
    /// # Errors
    ///
    /// Those of the topology queries.
    pub fn of(b: &Brep) -> Result<Self> {
        let faces = brep_faces(b, None)?;
        let mut beside: BTreeMap<FaceId, Vec<FaceId>> = BTreeMap::new();
        let mut on_rim: BTreeMap<VertexId, Vec<VertexId>> = BTreeMap::new();
        let (mut free_edges, mut branches, mut rings) = (0_usize, 0_usize, 0_usize);
        let mut loosest = 0.0_f64;
        for v in vertices(b, None)? {
            loosest = loosest.max(vertex::tolerance(b, v)?);
        }
        for e in brep_edges(b, None)? {
            loosest = loosest.max(edge::tolerance(b, e)?);
            if edge_is_lamina(b, e)? {
                free_edges += 1;
                match edge::start_end_vertices(b, e)? {
                    (Some(s), Some(t)) => {
                        on_rim.entry(s).or_default().push(t);
                        on_rim.entry(t).or_default().push(s);
                    }
                    // a ring with no vertex is a rim of its own
                    _ => rings += 1,
                }
            } else if edge::is_manifold(b, e)? {
                if let [f, g] = edge::faces(b, e, None)?.as_slice() {
                    beside.entry(*f).or_default().push(*g);
                    beside.entry(*g).or_default().push(*f);
                }
            } else {
                branches += 1;
            }
        }
        for &f in &faces {
            beside.entry(f).or_default();
        }
        Ok(Self {
            faces: faces.len(),
            pieces: joined(&beside),
            rims: joined(&on_rim) + rings,
            free_edges,
            branches,
            closes: regions(b, None)?.len() > 1,
            loosest,
            tolerance: b.tolerance(),
        })
    }

    /// Whether the body has a free edge: it is no closed one.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.free_edges > 0
    }

    /// Whether every edge bounds one face or joins two, and no faces close round a region: the
    /// surface bodies a face move takes.
    #[must_use]
    pub const fn is_plain(&self) -> bool {
        self.branches == 0 && !self.closes
    }

    /// Whether `after`, the body once its faces moved, hangs together as this one did (the
    /// module's docs), joined no more loosely than this one was or [`JOINED_WITHIN`] allows.
    #[must_use]
    pub const fn kept_by(&self, after: &Self) -> bool {
        after.is_plain()
            && (after.loosest <= self.loosest || after.loosest <= JOINED_WITHIN * self.tolerance)
            && after.faces == self.faces
            && after.pieces == self.pieces
            && after.rims == self.rims
            && after.free_edges <= self.free_edges
    }
}

/// How many pieces the links `links` (each written from both its ends) join their members into.
fn joined<T: Copy + Ord>(links: &BTreeMap<T, Vec<T>>) -> usize {
    let mut seen: BTreeSet<T> = BTreeSet::new();
    let mut pieces = 0;
    for &first in links.keys() {
        if !seen.insert(first) {
            continue;
        }
        pieces += 1;
        let mut open = vec![first];
        while let Some(at) = open.pop() {
            for &next in links.get(&at).into_iter().flatten() {
                if seen.insert(next) {
                    open.push(next);
                }
            }
        }
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three strips in a row, each with its own two free ends and the outer two with a free side:
    /// 3 faces, 1 piece, 1 rim of 8 edges.
    const STRIPS: SheetShape = SheetShape {
        faces: 3,
        pieces: 1,
        rims: 1,
        free_edges: 8,
        branches: 0,
        closes: false,
        loosest: 1e-6,
        tolerance: 1e-6,
    };

    #[test]
    fn links_join_into_pieces() {
        let links = BTreeMap::from([(1, vec![2]), (2, vec![1, 3]), (3, vec![2]), (4, vec![])]);
        assert_eq!(joined(&links), 2);
        assert_eq!(joined(&BTreeMap::<u8, Vec<u8>>::new()), 0);
    }

    /// The same shape and one with an edge closed to a point are kept; a face come off (2 pieces,
    /// 2 rims, 10 free edges), a slit (10 free edges in one rim), a corner whose free edges no
    /// longer meet (9), a lost face and three faces at an edge are not; nor is a corner that holds
    /// a gap of 0.1 in its tolerance, unless the body held one before.
    #[test]
    fn a_shape_is_kept_only_whole() {
        assert!(STRIPS.is_open() && STRIPS.is_plain());
        assert!(STRIPS.kept_by(&STRIPS));
        let with = |change: &dyn Fn(&mut SheetShape)| {
            let mut after = STRIPS;
            change(&mut after);
            STRIPS.kept_by(&after)
        };
        assert!(with(&|s| s.free_edges = 7));
        assert!(!with(&|s| (s.pieces, s.rims, s.free_edges) = (2, 2, 10)));
        assert!(!with(&|s| s.free_edges = 10));
        assert!(!with(&|s| s.free_edges = 9));
        assert!(!with(&|s| s.rims = 2));
        assert!(!with(&|s| s.faces = 2));
        assert!(!with(&|s| s.branches = 1));
        assert!(!with(&|s| s.closes = true));
        assert!(with(&|s| s.loosest = 9e-6));
        assert!(!with(&|s| s.loosest = 0.1));
        let loose = SheetShape {
            loosest: 0.1,
            ..STRIPS
        };
        assert!(loose.kept_by(&loose));
    }
}
