//! Not upstream (tangency-labs/solidcraft#34348): healing the face loops `SmTrimmingTools`'
//! face check refuses as "Face Loop has bad orientation" (test #3) and "Face Loop has zero
//! area" (test #4), where an exact edit fixes them without moving any geometry.
//!
//! For each face, each loop's orientation in the face's (u, v) is computed as the check
//! computes it (`SmFace::ComputeLoopOrientation`):
//!
//! 1. **Slits.** A loop of no area (orientation unknown) every edge of which this loop runs
//!    along twice, once each way, and no other face uses, encloses no part of the face: the
//!    face is the same point set without it. Its edges are deleted ([`delete_edge`], which
//!    splits a loop that runs along an edge twice) and the vertices left with no edge go with
//!    them ([`delete_vertex`]). The face must keep a loop of nonzero area.
//! 2. **Loops out of order.** A face whose loops are each counter-clockwise (an outer loop) or
//!    clockwise (an inner one), exactly one of them counter-clockwise but not listed first,
//!    has that loop moved to the head of its face uses' lists, as the check wants the outer
//!    loop first. Nothing else changes.
//!
//! Nothing else is touched: a zero-area loop whose edges also bound another face (removing it
//! would open the part), a face with more than one outer loop or none, and a loop whose
//! orientation cannot be computed are left as they are and listed in
//! [`FaceLoopsHealed::refused_faces`]. The work is one orientation computation per loop and
//! one deletion per slit edge, polled for cancellation face by face.

use std::collections::BTreeSet;

use crate::error::Result;
use crate::kernel::Kernel;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::topology::brep::p3::edit_brep;
use crate::topology::brep::p4::{delete_edge, delete_vertex, DeleteEnv};
use crate::topology::face::p2 as fp2;
use crate::topology::face::p3 as fp3;
use crate::topology::loopuse as lu1;
use crate::topology::{
    edge, vertex, vertexuse, Brep, EdgeId, FaceId, LoopId, VertexId, VertexuseId,
};

const OP: &str = "heal::face_loops";

/// Why a face whose loops fail the check was left as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopRefusal {
    /// The orientation of one of its loops could not be computed.
    OrientationUnknown,
    /// A loop of no area has an edge that another face uses too, or that the loop does not
    /// run along twice: removing the loop would leave a free edge.
    ZeroAreaLoopSharesEdges,
    /// No loop of the face runs counter-clockwise: it has no outer loop.
    NoOuterLoop,
    /// More than one loop runs counter-clockwise: the face would have to be split.
    SeveralOuterLoops,
}

/// What [`heal_face_loops`] did, face by face.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FaceLoopsHealed {
    /// Faces that had a slit loop removed, with how many loops each lost.
    pub dropped_loops: Vec<(FaceId, usize)>,
    /// Faces whose outer loop was moved to the head of their loops.
    pub reordered_faces: Vec<FaceId>,
    /// Faces whose loops fail the check and were left as they were, each with why.
    pub refused_faces: Vec<(FaceId, LoopRefusal)>,
}

impl FaceLoopsHealed {
    /// Whether anything was edited.
    #[must_use]
    pub fn edited(&self) -> bool {
        !self.dropped_loops.is_empty() || !self.reordered_faces.is_empty()
    }
}

/// A face's loops with the orientation of each, in order.
type LoopOrients = Vec<(LoopId, OrientType)>;

/// The orientation of each of `f`'s loops, in order; `None` when one cannot be computed.
fn orientations(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Option<LoopOrients>> {
    let loops = fp2::loops(b, f, false, None)?;
    let mut out = Vec::with_capacity(loops.len());
    for l in loops {
        match fp3::compute_loop_orientation(k, b, f, l, None, false) {
            Ok(o) => out.push((l, o)),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        }
    }
    Ok(Some(out))
}

/// Whether the orientations are the ones the check wants: the first loop outer
/// (counter-clockwise), the others inner (clockwise).
fn as_checked(loops: &[(LoopId, OrientType)]) -> bool {
    loops.iter().enumerate().all(|(ii, &(_, o))| {
        o == if ii == 0 {
            OrientType::Same
        } else {
            OrientType::Opposite
        }
    })
}

/// The edges of the zero-area loop `l` of `f`, when it is a slit: the loop runs along each of
/// them there and back (two mated pairs of uses on this face) and no other face uses any of them. `None` otherwise.
fn slit_edges(b: &Brep, f: FaceId, l: LoopId) -> Result<Option<Vec<EdgeId>>> {
    let along = lu1::loop_edges(b, l)?;
    if along.is_empty() {
        return Ok(None);
    }
    let mut edges: Vec<EdgeId> = Vec::new();
    for e in &along {
        let Some(e) = *e else { return Ok(None) };
        if !edges.contains(&e) {
            edges.push(e);
        }
    }
    for &e in &edges {
        // `loop_edges` names each edge once: an edge the loop runs along there and back has
        // its two mated pairs of edge uses (four) on this face and no other
        if b.edge(e)?.edgeuses.len() != 4 || edge::faces(b, e, None)?.iter().any(|&g| g != f) {
            return Ok(None);
        }
    }
    Ok(Some(edges))
}

/// The vertices at the ends of `edges`.
fn ends(b: &Brep, edges: &[EdgeId]) -> Result<BTreeSet<VertexId>> {
    let mut out = BTreeSet::new();
    for &e in edges {
        out.extend(b.edge(e)?.vertices);
    }
    Ok(out)
}

/// Whether every use of `v` is on face `f`: no wire use in the shell, no use on another
/// face. Only such a vertex goes when a slit of `f` leaves it with no edges; a vertex loop of
/// another face on it keeps it, and so does one of `f` that was there before the slit went.
fn only_on(b: &Brep, v: VertexId, f: FaceId) -> Result<bool> {
    for vu in vertex::vertexuses(b, v)? {
        if vertexuse::is_shell_vertexuse(b, vu)? {
            return Ok(false);
        }
        let Some(fu) = vertexuse::faceuse(b, vu)? else {
            return Ok(false);
        };
        if b.faceuse(fu)?.face != Some(f) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// What the first pass found a face needs.
enum Needs {
    /// Its slits' edges, deleted in the one edit of all slits.
    Slits(Vec<Vec<EdgeId>>),
    /// Its loops' order only, set in the one edit of all reorders.
    Order,
}

/// Heals the face loops of `b` the check refuses, where an exact edit fixes them (module
/// docs). Faces are visited in `b`'s order. All slits are removed in one edit and all faces
/// reordered in a second, so the topology is refreshed twice whatever the number of faces;
/// the work is bounded by the loops and edges of `b`, and the stop is checked at each face.
///
/// # Errors
///
/// [`crate::error::SolidError::Cancelled`] when the kernel's stop is set; those of the
/// topology reads and of the edge and vertex deletions (an edit that fails part way leaves `b`
/// edited: run it on a copy).
pub fn heal_face_loops(k: &mut Kernel, b: &mut Brep) -> Result<FaceLoopsHealed> {
    let mut healed = FaceLoopsHealed::default();

    // 1. Which faces fail, and the slits of each: zero-area loops of edges this face alone
    //    runs along, there and back.
    let mut failing: Vec<(FaceId, Needs)> = Vec::new();
    for f in b.face_list().to_vec() {
        k.check_cancelled(OP)?;
        let Some(loops) = orientations(k, b, f)? else {
            healed
                .refused_faces
                .push((f, LoopRefusal::OrientationUnknown));
            continue;
        };
        if as_checked(&loops) {
            continue;
        }
        let has_area = loops.iter().any(|&(_, o)| o != OrientType::Unknown);
        let mut slits: Vec<Vec<EdgeId>> = Vec::new();
        let mut shared = false;
        for &(l, o) in &loops {
            if o != OrientType::Unknown {
                continue;
            }
            match slit_edges(b, f, l)? {
                Some(edges) => slits.push(edges),
                None => shared = true,
            }
        }
        if shared || (!slits.is_empty() && !has_area) {
            healed
                .refused_faces
                .push((f, LoopRefusal::ZeroAreaLoopSharesEdges));
            continue;
        }
        failing.push((
            f,
            if slits.is_empty() {
                Needs::Order
            } else {
                Needs::Slits(slits)
            },
        ));
    }

    // 2. One edit removes every slit. A slit's edges are its face's alone, so the slits of
    //    different faces share no edge.
    if failing.iter().any(|(_, n)| matches!(n, Needs::Slits(_))) {
        edit_brep(k, b, |k, b, scope| {
            let mut env = DeleteEnv::from_notify(scope.env);
            for (f, needs) in &failing {
                let Needs::Slits(slits) = needs else { continue };
                k.check_cancelled(OP)?;
                for edges in slits {
                    let vertices = ends(b, edges)?;
                    // vertex loops already on the ends: not the slit's, they keep their vertex
                    let mut held: Vec<VertexuseId> = Vec::new();
                    for &v in &vertices {
                        for vu in vertex::vertexuses(b, v)? {
                            if vertexuse::is_loop_vertexuse(b, vu)? {
                                held.push(vu);
                            }
                        }
                    }
                    for &e in edges {
                        delete_edge(k, b, &mut env, e, None)?;
                    }
                    // deleting a slit's edges leaves its far ends as vertex loops of the face
                    for v in vertices {
                        if b.vertex(v).is_ok()
                            && vertex::edges(b, v, None)?.is_empty()
                            && only_on(b, v, *f)?
                            && !vertex::vertexuses(b, v)?.iter().any(|vu| held.contains(vu))
                        {
                            delete_vertex(k, b, &mut env, v)?;
                        }
                    }
                }
            }
            Ok(())
        })?;
        for (f, needs) in &failing {
            if let Needs::Slits(slits) = needs {
                healed.dropped_loops.push((*f, slits.len()));
            }
        }
    }

    // 3. The one outer loop of each failing face, first; then one edit sets every order.
    let mut reorders: Vec<(FaceId, LoopId, LoopOrients)> = Vec::new();
    for (f, _) in failing {
        k.check_cancelled(OP)?;
        if b.face(f).is_err() {
            continue;
        }
        let Some(loops) = orientations(k, b, f)? else {
            healed
                .refused_faces
                .push((f, LoopRefusal::OrientationUnknown));
            continue;
        };
        if as_checked(&loops) {
            continue;
        }
        if loops.iter().any(|&(_, o)| o == OrientType::Unknown) {
            healed
                .refused_faces
                .push((f, LoopRefusal::ZeroAreaLoopSharesEdges));
            continue;
        }
        let outer: Vec<LoopId> = loops
            .iter()
            .filter(|&&(_, o)| o == OrientType::Same)
            .map(|&(l, _)| l)
            .collect();
        match outer.as_slice() {
            [] => healed.refused_faces.push((f, LoopRefusal::NoOuterLoop)),
            [one] => reorders.push((f, *one, loops)),
            _ => healed
                .refused_faces
                .push((f, LoopRefusal::SeveralOuterLoops)),
        }
    }
    if !reorders.is_empty() {
        edit_brep(k, b, |k, b, _| {
            for (_, outer, loops) in &reorders {
                k.check_cancelled(OP)?;
                crate::topology::trimming_tools::put_loop_first(b, *outer)?;
                for &(l, o) in loops {
                    let (x, y) = lu1::loop_loopuses(b, l)?;
                    for lu in std::iter::once(x).chain(y) {
                        lu1::set_orientation(b, lu, o)?;
                    }
                }
            }
            Ok(())
        })?;
        healed
            .reordered_faces
            .extend(reorders.iter().map(|&(f, _, _)| f));
    }
    Ok(healed)
}
