//! Not upstream: a face of two edges whose offset is empty, taken out of the offset and its
//! two neighbours' offsets mated across it.
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`OffsetExecutive::eliminate_empty_lenses`] | none |
//!
//! **The event.** A face P bounded by one loop of two edges (a lens: a notch's ceiling where it
//! meets a curved wall, a sliver between two faces), each edge between P and a neighbour (N1 and
//! N2, two faces), meets the neighbours at its two vertices, where only P, N1 and N2 meet. Its
//! offset P' is bounded by the two curves N1' ∩ P' and N2' ∩ P', which meet at the offsets of
//! the two vertices, the points of P', N1' and N2'. As the distance grows the lens's offset can
//! shrink to nothing: the two curves come together, touch and part, and the three offsets no
//! longer meet. P is eliminated by the offset, one of the changes of topology a shell meets
//! (Forsyth 1995): past it P has no offset face, and N1' and N2' meet each other directly
//! where P was, so the edges N1 ∩ N2 at the lens's two vertices continue into one another along
//! N1' ∩ N2'.
//!
//! **How it is decided.** Each offset edge's trim (`TrimExtendedEdge`) intersects its curve
//! with the extended offsets of the faces beside its ends. An edge of the lens whose curve meets
//! no neighbour's offset at either end has only the drops of its vertices for ends
//! (`TrimmedEdge::unreached`); where both edges of the lens are such, neither curve reaches the
//! third offset at either vertex, so the curves do not meet within the faces' extensions, and
//! the region they bound on P' is empty (it closes only at their meetings: the lens's offset has
//! no corners). The decision rests on those intersections, the trim's own, over extensions as
//! long as the trim's.
//!
//! **What is built.** The lens's offset faces are deleted with their relations, and the offsets
//! of its two edges on N1' and N2' are mated across it (`MateEdges` of the two neighbours'
//! edge uses, as WR-346 mates across a collapsed round): both take the curve N1' ∩ N2' from
//! where the offset of the edge N1 ∩ N2 at one of the lens's vertices ends to where the one at
//! the other vertex does. Those edges lie between the curve's own two faces, so their surfaces
//! cut nothing of it; the trim takes their mated ends instead (`TrimExtendedEdge`'s
//! `between_faces`). The result has a vertex of two edges at each: N1 ∩ N2, its continuation
//! across the lens, and N1 ∩ N2 again (or the same edge, where one edge N1 ∩ N2 joins the
//! lens's two vertices), on one curve.
//!
//! Deviations: none (no upstream counterpart). No recursion.
//!
//! Reference: M. Forsyth, "Shelling and offsetting bodies", Proc. Third ACM Symposium on Solid
//! Modeling and Applications (1995) 373–381.

use std::collections::BTreeSet;

use super::p1::{forget_seconds, OffsetExecutive};
use super::p2::OffsetNotifications;
use crate::error::{Result, SolidError};
use crate::geom::context::MarkType;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::surface::p2::SurfaceKind;
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p3::{delete_face_with_body_identity, DeleteFaceOptions};
use crate::topology::edge::{self, NotificationStores, NotifyState};
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::{p2 as face2, p4 as face4};
use crate::topology::{vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

const OP: &str = "offset::offset_executive::empty_lens";

/// A face of `original` bounded by one loop of two edges, each shared with one other face
/// (two faces in all), whose two vertices are where only the three faces meet: its two edges
/// and its two neighbours. `None` for any other face.
fn lens(original: &Brep, p: FaceId) -> Result<Option<[(EdgeId, FaceId); 2]>> {
    let Some(sides) = two_sides(original, p)? else {
        return Ok(None);
    };
    let [(e1, n1), (_, n2)] = sides;
    for v in [
        edge::start_vertex(original, e1)?,
        edge::end_vertex(original, e1)?,
    ] {
        let v = v.ok_or_else(|| missing("edge without vertex"))?;
        if faces_at(original, v)? != sorted(vec![p, n1, n2]) {
            return Ok(None);
        }
    }
    Ok(Some(sides))
}

/// A face of `original` bounded by one loop of two open edges, each shared with one other
/// face (two faces in all): its two edges and its two neighbours. `None` for any other face.
fn two_sides(original: &Brep, p: FaceId) -> Result<Option<[(EdgeId, FaceId); 2]>> {
    let Some(fu) = face2::upward_faceuse(original, p)? else {
        return Ok(None);
    };
    let loopuses = original.faceuse(fu)?.loopuses.clone();
    let [lu] = loopuses.as_slice() else {
        return Ok(None);
    };
    let uses = eu::loopuse_edgeuses(original, *lu)?;
    let [u1, u2] = uses.as_slice() else {
        return Ok(None);
    };
    let mut sides = Vec::new();
    for &u in [u1, u2] {
        let e = eu::edge(original, u)?.ok_or_else(|| missing("edge use without edge"))?;
        if edge::start_vertex(original, e)? == edge::end_vertex(original, e)? {
            return Ok(None);
        }
        let faces = edge::faces(original, e, None)?;
        let [a, b] = faces.as_slice() else {
            return Ok(None);
        };
        let n = if *a == p { *b } else { *a };
        if n == p || (*a != p && *b != p) {
            return Ok(None);
        }
        sides.push((e, n));
    }
    let [(e1, n1), (e2, n2)] = sides.as_slice() else {
        return Ok(None);
    };
    if e1 == e2 || n1 == n2 {
        return Ok(None);
    }
    Ok(Some([(*e1, *n1), (*e2, *n2)]))
}

/// The faces of `original` at vertex `v`, sorted, each once.
fn faces_at(original: &Brep, v: VertexId) -> Result<Vec<FaceId>> {
    Ok(sorted(vertex::faces(original, v)?))
}

fn sorted(mut faces: Vec<FaceId>) -> Vec<FaceId> {
    faces.sort_unstable();
    faces.dedup();
    faces
}

/// Not upstream (#24625): a lens on an open face's plane. A face P of `original` bounded
/// by one loop whose edges are each shared with one other face, two faces in all (N1, N2),
/// in two runs: from a vertex A to a vertex B along N1, and from B back to A along N2 (a
/// run may be split by a vertex of its neighbour's own, a seam's), where A and B are where
/// P, N1, N2 and one face O of `open` meet, the same O at both, P lying on O's plane and
/// facing the other way (a boss's underside where it overhangs a round that falls away from
/// the open face it stands on). `None` for any other face.
fn open_lens(original: &Brep, p: FaceId, open: &[FaceId]) -> Result<Option<OpenLens>> {
    let Some(fu) = face2::upward_faceuse(original, p)? else {
        return Ok(None);
    };
    let loopuses = original.faceuse(fu)?.loopuses.clone();
    let [lu] = loopuses.as_slice() else {
        return Ok(None);
    };
    // each edge of the loop, in its order, with its two vertices and its neighbour
    let mut sides: Vec<(EdgeId, [VertexId; 2], FaceId)> = Vec::new();
    for u in eu::loopuse_edgeuses(original, *lu)? {
        let e = eu::edge(original, u)?.ok_or_else(|| missing("edge use without edge"))?;
        let (Some(v0), Some(v1)) = (
            edge::start_vertex(original, e)?,
            edge::end_vertex(original, e)?,
        ) else {
            return Ok(None);
        };
        if v0 == v1 {
            return Ok(None);
        }
        let faces = edge::faces(original, e, None)?;
        let [f0, f1] = faces.as_slice() else {
            return Ok(None);
        };
        let n = if *f0 == p { *f1 } else { *f0 };
        if n == p || (*f0 != p && *f1 != p) {
            return Ok(None);
        }
        sides.push((e, [v0, v1], n));
    }
    let count = sides.len();
    if count < 2 {
        return Ok(None);
    }
    // where the neighbour changes along the loop: exactly twice
    let at = |i: usize| sides.get(i % count);
    let mut changes = Vec::new();
    for i in 0..count {
        let (Some(prev), Some(next)) = (at(i + count - 1), at(i)) else {
            return Ok(None);
        };
        if prev.2 != next.2 {
            changes.push((prev, next));
        }
    }
    let [(p0, n0), (p1, n1)] = changes.as_slice() else {
        return Ok(None);
    };
    let shared = |x: &(EdgeId, [VertexId; 2], FaceId), y: &(EdgeId, [VertexId; 2], FaceId)| {
        x.1.iter()
            .copied()
            .filter(|v| y.1.contains(v))
            .collect::<Vec<VertexId>>()
    };
    // the two run ends: one vertex at each change, or, where each run is one edge (both
    // edges between the same two vertices), those two
    let ends = match (shared(p0, n0).as_slice(), shared(p1, n1).as_slice()) {
        ([a], [b]) if a != b => [*a, *b],
        ([a, b], [_, _]) => [*a, *b],
        _ => return Ok(None),
    };
    let (Some(o_side), Some(other)) = (
        sides.first().map(|s| s.2),
        sides
            .iter()
            .map(|s| s.2)
            .find(|&n| Some(n) != sides.first().map(|s| s.2)),
    ) else {
        return Ok(None);
    };
    let neighbours = [o_side, other];
    let mut o = None;
    for v in ends {
        let at_v = faces_at(original, v)?;
        let others: Vec<FaceId> = at_v
            .iter()
            .copied()
            .filter(|f| *f != p && !neighbours.contains(f))
            .collect();
        let ([one], 4) = (others.as_slice(), at_v.len()) else {
            return Ok(None);
        };
        if !open.contains(one) || o.is_some_and(|o| o != *one) {
            return Ok(None);
        }
        o = Some(*one);
    }
    let Some(o) = o else {
        return Ok(None);
    };
    let (Some((at_p, out_p)), Some((at_o, out_o))) =
        (outward_plane(original, p)?, outward_plane(original, o)?)
    else {
        return Ok(None);
    };
    let tol = original.tolerance();
    if out_p.dot(out_o) > -1.0 + EFF_ZERO_SQRT || (at_p - at_o).dot(out_o).abs() > tol {
        return Ok(None);
    }
    // each run's edge at each run end
    let mut at_ends = Vec::new();
    for (e, vs, _) in &sides {
        for v in ends {
            if vs.contains(&v) {
                at_ends.push((*e, v));
            }
        }
    }
    Ok(Some(OpenLens {
        face: p,
        open: o,
        vertices: ends,
        neighbours,
        edges: sides.iter().map(|s| s.0).collect(),
        at_ends,
    }))
}

/// The plane face `f` of `b` lies on, by a point and its unit normal facing out of the body;
/// `None` for a face on any other surface.
pub(super) fn outward_plane(b: &Brep, f: FaceId) -> Result<Option<(Point3, Vec3)>> {
    let Some(surface) = face2::surface(b, f)? else {
        return Ok(None);
    };
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return Ok(None);
    };
    let (point, normal, _) = plane.is_planar();
    let Ok(normal) = normal.unitize() else {
        return Ok(None);
    };
    let Some(fu) = face2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let out = match eu::faceuse_orientation(b, fu)? {
        OrientType::Same => normal,
        _ => normal * -1.0,
    };
    Ok(Some((point, out)))
}

/// Not upstream (#24625): a face on an open face's plane, of two runs of edges
/// (`open_lens`).
pub(super) struct OpenLens {
    /// The face.
    pub(super) face: FaceId,
    /// The open face whose plane it lies on.
    pub(super) open: FaceId,
    /// Its two run ends.
    pub(super) vertices: [VertexId; 2],
    /// Its two neighbours.
    pub(super) neighbours: [FaceId; 2],
    /// Its edges.
    pub(super) edges: Vec<EdgeId>,
    /// Each run's edge at each run end, with that end.
    pub(super) at_ends: Vec<(EdgeId, VertexId)>,
}

impl OpenLens {
    /// Whether `edge` of `original` runs between this lens's two run ends and is not one of
    /// its edges: its trim waits for theirs.
    pub(super) fn spans(&self, original: &Brep, edge: EdgeId) -> Result<bool> {
        if self.edges.contains(&edge) {
            return Ok(false);
        }
        let (Some(a), Some(b)) = (
            edge::start_vertex(original, edge)?,
            edge::end_vertex(original, edge)?,
        ) else {
            return Ok(false);
        };
        Ok(a != b && self.vertices.contains(&a) && self.vertices.contains(&b))
    }
}

fn missing(why: &'static str) -> SolidError {
    SolidError::invalid_input(OP, why)
}

impl OffsetExecutive {
    /// Not upstream (#24625): the faces of two edges on an open face's plane (`open_lens`)
    /// whose two neighbours both move, each with its vertices and its two edges: those whose
    /// offset may be empty, decided once their edges are trimmed (`note_open_lenses`).
    ///
    /// # Errors
    ///
    /// Those of the topology queries.
    pub(super) fn open_lens_candidates(&self, original: &Brep) -> Result<Vec<OpenLens>> {
        let mut found = Vec::new();
        if !self.inset() || self.shell_faces().is_empty() {
            return Ok(found);
        }
        let open = self.shell_faces().to_vec();
        for p in bp1::faces(original, None)? {
            if open.contains(&p) || self.is_collapsed_face(p) {
                continue;
            }
            let Some(lens) = open_lens(original, p, &open)? else {
                continue;
            };
            if lens
                .neighbours
                .iter()
                .any(|n| open.contains(n) || self.is_collapsed_face(*n))
            {
                continue;
            }
            found.push(lens);
        }
        Ok(found)
    }

    /// Not upstream (#24625): notes each of `candidates` whose offset is empty, with its run
    /// ends: the offsets of the open face's neighbours' edges between them run on across it
    /// (the trim's `whole_across_open_lens`), and its offsets are deleted. As an empty lens's
    /// (`eliminate_empty_lenses`), the offset is empty where neither run's offset is bounded
    /// by a neighbour's offset at either run end (each took the end's drop): the two runs'
    /// offsets do not meet there, and the region they bound on the lens's offset closes only
    /// at their meetings. Run once the lenses' edges are trimmed, before the edges between
    /// their run ends.
    ///
    /// # Errors
    ///
    /// Those of the topology queries.
    pub(super) fn note_open_lenses(
        &mut self,
        original: &Brep,
        candidates: &[OpenLens],
    ) -> Result<()> {
        for lens in candidates {
            let mut empty = !lens.at_ends.is_empty();
            for &(e, v) in &lens.at_ends {
                let dropped = edge::edgeuses(original, e, None, None)?
                    .iter()
                    .any(|u| self.dropped_ends.contains(&(*u, v)));
                // an edge whose two faces' offsets do not meet along it (it could not be
                // mated: no curve of theirs to trim) gives the run's offset no end there
                let parted = edge::edgeuses(original, e, None, None)?
                    .iter()
                    .all(|u| !self.mated_edgeuses.contains(u));
                empty = empty && (dropped || parted);
            }
            if !empty {
                continue;
            }
            self.open_lenses.insert(lens.face);
            self.open_lens_vertices.extend(lens.vertices);
            self.open_lens_rings
                .push((lens.face, lens.open, lens.neighbours));
        }
        Ok(())
    }

    /// Not upstream (#24625): whether the edge of source uses `edgeuse` and `radial` lies
    /// between the open face of a noted lens on its plane and one of the lens's neighbours
    /// (`open_lens_rings`).
    ///
    /// # Errors
    ///
    /// Those of the topology queries.
    pub(super) fn around_open_lens(
        &self,
        original: &Brep,
        edgeuse: EdgeuseId,
        radial: EdgeuseId,
    ) -> Result<bool> {
        if self.open_lens_rings.is_empty() {
            return Ok(false);
        }
        let (Some(a), Some(b)) = (eu::face(original, edgeuse)?, eu::face(original, radial)?) else {
            return Ok(false);
        };
        Ok(self
            .open_lens_rings
            .iter()
            .any(|(_, o, ns)| (a == *o && ns.contains(&b)) || (b == *o && ns.contains(&a))))
    }

    /// Not upstream: takes out of the offset every face of two edges whose offset is empty
    /// (see the module notes) and mates its neighbours' offsets across it. Run once every
    /// edge is mated, before the loop gaps are closed.
    ///
    /// # Errors
    ///
    /// Those of the mating across the lens, the topology queries and `DeleteFace`.
    pub(super) fn eliminate_empty_lenses(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        mark_type: MarkType,
        marked: &BTreeSet<EdgeuseId>,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        if self.unreached_edgeuses.is_empty() {
            return Ok(());
        }
        let mut gone: BTreeSet<FaceId> = BTreeSet::new();
        let mut gone_list: Vec<FaceId> = Vec::new();
        for p in bp1::faces(original, None)? {
            if self.shell_faces().contains(&p) || self.is_collapsed_face(p) {
                continue;
            }
            let Some([(e1, n1), (e2, n2)]) = lens(original, p)? else {
                continue;
            };
            // the neighbours both move (an open face's offset is the face itself)
            if [n1, n2]
                .iter()
                .any(|n| self.shell_faces().contains(n) || self.is_collapsed_face(*n))
            {
                continue;
            }
            let reached = |e: EdgeId| -> Result<bool> {
                Ok(edge::edgeuses(original, e, None, None)?
                    .iter()
                    .all(|u| !self.unreached_edgeuses.contains(u)))
            };
            if reached(e1)? || reached(e2)? {
                continue;
            }
            // the neighbours' edge uses whose offsets were mated, with those offsets
            let offset_on = |e: EdgeId, n: FaceId| -> Result<Option<(EdgeuseId, EdgeuseId)>> {
                for u in edge::edgeuses(original, e, None, None)? {
                    if eu::face(original, u)? != Some(n) {
                        continue;
                    }
                    if let Some(off) = self.offset_edgeuse(u) {
                        return Ok(Some((u, off)));
                    }
                }
                Ok(None)
            };
            let (Some((u1, off1)), Some((u2, off2))) = (offset_on(e1, n1)?, offset_on(e2, n2)?)
            else {
                continue;
            };
            self.eliminated_lenses.insert(p);
            let mut stores = NotificationStores {
                records: &mut *notifications.records,
                attributes: &mut *notifications.attributes,
                key_of: notifications.original_key_of,
            };
            self.mate_edges_across_with_marked(
                kernel,
                original,
                u1,
                u2,
                off1,
                off2,
                mark_type,
                marked,
                &mut stores,
                notifications.result_key_of,
            )?;
            let (same, opposite) = face2::faceuses(original, p)?;
            for fu in [same, opposite].into_iter().flatten() {
                for f in self.faceuse_to_faces.seconds(fu) {
                    if gone.insert(f) {
                        gone_list.push(f);
                    }
                }
            }
        }
        // (#24625) a lens on an open face's plane whose offset is empty goes too; its
        // neighbours' offsets were not mated across it: the edges along the open face run on
        // across it instead (`find_open_lenses`)
        for &p in &self.open_lenses {
            // the caps along its edges go with it
            for e in face4::edges(original, p, None, false, None)? {
                for f in self.edge_to_faces.seconds(e) {
                    if gone.insert(f) {
                        gone_list.push(f);
                    }
                }
            }
            let (same, opposite) = face2::faceuses(original, p)?;
            for fu in [same, opposite].into_iter().flatten() {
                for f in self.faceuse_to_faces.seconds(fu) {
                    if gone.insert(f) {
                        gone_list.push(f);
                    }
                }
            }
        }
        if gone_list.is_empty() {
            return Ok(());
        }
        let mut offset = self
            .take_offset_brep()
            .ok_or_else(|| missing("no offset B-rep"))?;
        let r = delete_offset_faces(kernel, &mut offset, &gone_list, notifications);
        self.set_offset_brep(offset);
        let gone_eus = r?;
        forget_seconds(&mut self.edgeuse_to_edgeuses, &gone_eus, None)?;
        self.forget_faces(&gone)
    }
}

/// Deletes the offset faces `faces` of `b`, with their edges and vertices, returning the
/// edge uses that went with them.
fn delete_offset_faces(
    kernel: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    notifications: &mut OffsetNotifications<'_>,
) -> Result<BTreeSet<EdgeuseId>> {
    let mut gone_eus: BTreeSet<EdgeuseId> = BTreeSet::new();
    let body = notifications.result_brep;
    for &face in faces {
        for e in face4::edges(b, face, None, false, None)? {
            gone_eus.extend(edge::edgeuses(b, e, None, None)?);
        }
        let mut stores = NotificationStores {
            records: &mut *notifications.records,
            attributes: &mut *notifications.attributes,
            key_of: notifications.result_key_of,
        };
        NotifyState::from_kernel_stores(&mut stores).with_kernel_env(kernel, |kernel, env| {
            delete_face_with_body_identity(
                kernel,
                b,
                env,
                face,
                DeleteFaceOptions {
                    delete_edges_vertices: true,
                    do_region_nesting: true,
                    region_to_keep: None,
                },
                body,
            )
        })?;
    }
    Ok(gone_eus)
}
