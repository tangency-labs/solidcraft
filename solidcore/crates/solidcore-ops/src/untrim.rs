//! Untrim: a face restored towards its surface. The holes asked for are taken away
//! (`SmFace::DeleteInnerLoop`, on a copy where they are lamina); with `outer`, the outer boundary
//! goes back to a box of the surface's parameters (a free-form surface's own, an analytic one's
//! the box of the face's outer loop, the union of the kernel's boxes of its trims; asked
//! [`Outer::Full`], a cylinder, cone, sphere or torus grown past that box to its full turn, and to its
//! poles, wherever it closes: the kernel's [`closed_whole`]), and the holes
//! kept are rebuilt in that face from their own edges' curves and intervals (closing a loop splits
//! off the face inside it, which is deleted). The new face and the rebuilt edges carry the
//! attributes of the face and edges they stand for.
//!
//! The face and the holes are record indices ([`Order`]): a hole is named by any record edge of
//! its loop. Which face or hole a pick means is the application's. Ops sequences the kernel's
//! calls and compares what they return; it computes nothing.

use solidcore::curve::curve::Curve;
use solidcore::error::native_failure;
use solidcore::geom::extent1d::Extent1d;
use solidcore::geom::tol::USE_DEFAULT;
use solidcore::geom::vector3d::Point3;
use solidcore::kernel::Kernel;
use solidcore::nurbs::b_spline_surface_n_lib::p2::OrientType;
use solidcore::surface::surface::{Surface, SurfaceKind};
use solidcore::topology::brep::p2::{copy_source_ref, CopyNotifyState};
use solidcore::topology::brep::p3::{
    brep_copy_mapped, delete_face, new_brep, split_disconnected_shells, with_kernel_callbacks,
    DeleteFaceOptions,
};
use solidcore::topology::brep::p5::remove_topological_joins;
use solidcore::topology::brep::p5::{make_edge_in_face, EdgeInFace};
use solidcore::topology::brep::p7::copy_faces_from;
use solidcore::topology::brep::p9::make_vertex_loop;
use solidcore::topology::brep::sheet::{closed_whole, face_on};
use solidcore::topology::edgeuse::p1 as eu_p1;
use solidcore::topology::face::{p1 as face_p1, p2 as face_p2};
use solidcore::topology::loopuse::{loop_edges, loop_loopuses, loop_uv_span, notify_ref};
use solidcore::topology::topology_traverser::Marks;
use solidcore::topology::{edge, Brep, EdgeId, FaceId, LoopId, VertexId};
use solidcore::EntityRef;
use solidcore_convert::brep::Order;

use crate::body::{copy_attributes, copy_attributes_within, upward, Body};
use crate::error::status;
use crate::session::run_on;
use crate::split::copies_of;
use crate::{Error, Result};

/// The holes [`untrim_face`] takes away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holes<'a> {
    /// Every inner loop.
    All,
    /// The inner loop each record edge (an index into the body's [`Order`]) lies on.
    Along(&'a [usize]),
}

/// What [`untrim_face`] does with the face's outer boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outer {
    /// Kept as it is.
    Kept,
    /// Back on the surface's parameter box: a free-form surface's own, an analytic one's the
    /// box of the face's span.
    Span,
    /// As [`Outer::Span`], a cylinder, cone, sphere or torus grown past the face's span in each direction where it closes (a full turn) or ends
    /// at points on both sides (a sphere's poles), the kernel's [`closed_whole`]; a direction
    /// that does neither (a cylinder's height) keeps the span, and a surface of any other kind is
    /// as [`Outer::Span`] has it.
    Full,
}

impl From<bool> for Outer {
    /// `true`: [`Outer::Span`] (what `outer` asked before [`Outer::Full`]); `false`:
    /// [`Outer::Kept`].
    fn from(outer: bool) -> Self {
        if outer {
            Self::Span
        } else {
            Self::Kept
        }
    }
}

/// The refusal of [`Outer::Full`] where the kernel cannot grow the face's surface past its span
/// ([`closed_whole`] fails other than by a defect or a stop): `outer: true` still restores the
/// span.
pub const NOT_GROWN: &str =
    "growing this face's surface to its full turn (outer: true restores its span)";

/// [`closed_whole`]'s answer `r` for [`Outer::Full`]: the surface grown (or `None`, nothing
/// grows), or, where the kernel cannot grow it, the refusal [`NOT_GROWN`] naming why; a defect
/// of the port or a stop (`native_failure`'s) passes as the kernel's error.
fn grown_or_refused(
    r: solidcore::error::Result<Option<Surface>>,
) -> solidcore::error::Result<std::result::Result<Option<Surface>, Error>> {
    Ok(native_failure(r)?.ok_or(Error::Unsupported(NOT_GROWN)))
}

/// A rebuilt hole that did not close as one loop round one disc.
fn hole_refused() -> Error {
    Error::Exception
}

/// One edge of a hole to rebuild: its edge, how the loop runs along it, its ends as the loop
/// runs, its curve and interval.
struct Piece {
    edge: EdgeId,
    orient: OrientType,
    from: Point3,
    to: Point3,
    curve: Curve,
    interval: Extent1d,
}

/// The pieces of loop `l`; `None` for an edge with no curve or ends.
fn pieces_of(b: &Brep, l: LoopId) -> solidcore::Result<Option<Vec<Piece>>> {
    let (lu, _) = loop_loopuses(b, l)?;
    let mut out = Vec::new();
    for eu in eu_p1::loopuse_edgeuses(b, lu)? {
        let Some(e) = eu_p1::edge(b, eu)? else {
            return Ok(None);
        };
        let ed = b.edge(e)?;
        let Some(curve) = ed.curve.clone() else {
            return Ok(None);
        };
        let (Some(v0), Some(v1)) = edge::start_end_vertices(b, e)? else {
            return Ok(None);
        };
        let same = eu_p1::orientation(b, eu)? == OrientType::Same;
        let (p0, p1) = (b.vertex(v0)?.point, b.vertex(v1)?.point);
        let (from, to) = if same { (p0, p1) } else { (p1, p0) };
        out.push(Piece {
            edge: e,
            orient: if same {
                OrientType::Same
            } else {
                OrientType::Opposite
            },
            from,
            to,
            curve,
            interval: ed.interval,
        });
    }
    Ok((!out.is_empty()).then_some(out))
}

/// Whether `f` is bounded by one loop of exactly the edges `made`.
fn is_disc(b: &Brep, f: FaceId, made: &[EdgeId]) -> solidcore::Result<bool> {
    let loops = face_p2::loops(b, f, false, None)?;
    let [l] = loops.as_slice() else {
        return Ok(false);
    };
    let edges: Vec<EdgeId> = loop_edges(b, *l)?.into_iter().flatten().collect();
    Ok(edges.len() == made.len() && edges.iter().all(|e| made.contains(e)))
}

/// The hole `pieces` (edges of `src`, or of `r` itself for `None`) rebuilt in `face` of `r`:
/// vertices and edges made in the face, the face the closed loop splits off inside it deleted.
/// `face` becomes the face that keeps the rest.
fn rebuild_hole(
    k: &mut Kernel,
    src: Option<&Brep>,
    r: &mut Brep,
    face: &mut FaceId,
    pieces: &[Piece],
) -> solidcore::Result<Result<()>> {
    let Some(first_piece) = pieces.first() else {
        return Ok(Err(hole_refused()));
    };
    let editing = r.editing_enabled();
    r.set_editing_enabled(true);
    let tol = r.tolerance();
    // each edit notifies through the kernel's callbacks with the body's own attributes
    let vertex_loop = |k: &mut Kernel, r: &mut Brep, face: FaceId, at: Point3| {
        with_kernel_callbacks(k, r, |_, r, env| {
            make_vertex_loop(r, face, at, OrientType::Opposite, env)
        })
    };
    let done = (|| -> solidcore::Result<Result<()>> {
        let (_, first) = match vertex_loop(k, r, *face, first_piece.from) {
            Ok(v) => v,
            Err(e) => return Ok(Err(status(e))),
        };
        let mut at = first;
        let mut made = Vec::new();
        let mut split = None;
        for (i, p) in pieces.iter().enumerate() {
            let last = i + 1 == pieces.len();
            let next = if last {
                first
            } else {
                match vertex_loop(k, r, *face, p.to) {
                    Ok((_, v)) => v,
                    Err(e) => return Ok(Err(status(e))),
                }
            };
            let curve = p.curve.copy(k)?;
            let mut out = EdgeInFace::default();
            if let Err(e) = make_edge_in_face(
                k,
                r,
                true,
                Some(*face),
                Some(at),
                Some(next),
                curve,
                None,
                p.interval,
                p.orient,
                tol,
                &mut out,
                None,
            ) {
                return Ok(Err(status(e)));
            }
            let Some(e) = out.edge else {
                return Ok(Err(Error::Empty));
            };
            match src {
                Some(s) => copy_attributes(s, EntityRef::Edge(p.edge), r, EntityRef::Edge(e))?,
                None => copy_attributes_within(r, EntityRef::Edge(p.edge), EntityRef::Edge(e))?,
            }
            made.push(e);
            if let Some(nf) = out.face {
                if !last || split.is_some() {
                    return Ok(Err(hole_refused()));
                }
                split = Some(nf);
            }
            at = next;
        }
        let Some(split) = split else {
            return Ok(Err(hole_refused()));
        };
        // one of the two faces is the disc inside the hole: it goes, its edges stay on the other
        let disc = if is_disc(r, split, &made)? {
            split
        } else if is_disc(r, *face, &made)? {
            *face
        } else {
            return Ok(Err(hole_refused()));
        };
        let rest = if disc == split { *face } else { split };
        let deleted = with_kernel_callbacks(k, r, |k, r, env| {
            let mut marks = Marks::default();
            let options = DeleteFaceOptions {
                delete_edges_vertices: false,
                ..DeleteFaceOptions::default()
            };
            delete_face(k, r, env, &mut marks, disc, options)
        });
        if let Err(e) = deleted {
            return Ok(Err(status(e)));
        }
        *face = rest;
        Ok(Ok(()))
    })();
    r.set_editing_enabled(editing);
    r.refresh_cached_topology();
    done
}

/// Record face `face` of `body` (an index into `order`) restored towards its surface: the holes
/// `holes` names taken away and its outer boundary as `outer` says ([`Outer`]: kept, back on
/// its surface's parameter box, a free-form surface's own, an analytic one's the box of the
/// face's outer loop, or with a cylinder, cone, sphere or torus grown to its full turn and poles where it
/// closes). The face alone in a body of its own, or with `in_place` the whole body with it
/// replaced. The new face and its rebuilt edges carry the attributes of those they stand for;
/// the face faces the way it did. `body` is unchanged.
///
/// # Errors
/// - [`Error::Argument`]: a face or edge past the record's list, an edge on no hole of the
///   face, or no hole asked for without `outer`;
/// - [`Error::Unsupported`] (with what): a face with no loop or surface, a hole of a face of a
///   solid or of a closed sheet taken away in place, its outer boundary kept, while a face that
///   doesn't merge into it is sewn there ([`SOLID_IN_PLACE`], [`CLOSED_IN_PLACE`]), a hole edge
///   the face itself uses again, an outer loop with no box, a hole edge with no curve;
/// - [`Error::Empty`]: the face not copied out as one face;
/// - [`Error::Exception`]: a kept hole that does not close round one disc when rebuilt;
/// - the kernel's errors.
pub fn untrim_face(
    body: &Body,
    order: &Order,
    face: usize,
    holes: Holes<'_>,
    outer: impl Into<Outer>,
    in_place: bool,
) -> Result<Body> {
    untrim_face_noted(body, order, face, holes, outer, in_place, true).map(|u| u.body)
}

/// What [`untrim_face_noted`] made: the body, and the faces it left with free edges.
#[derive(Debug)]
pub struct Untrimmed {
    /// The face alone, or with `in_place` the whole body with it replaced.
    pub body: Body,
    /// The record faces of `body` in (indices into its `order`, ascending) that shared an edge
    /// with the untrimmed face and share it no more: their edges there are left free. Only an
    /// untrim in place leaves any: a face sewn into a hole taken away that does not lie on the
    /// face's surface, a face sewn into a hole kept or along the outer boundary when that is
    /// restored (the restored face's edges are its own).
    pub freed: Vec<usize>,
}

/// [`untrim_face`], with the faces it leaves with free edges ([`Untrimmed::freed`]), and with
/// `merge_sewn` saying what becomes of the faces sewn into a hole taken away in place.
///
/// In place, a hole taken away may have other faces sewn into it (tangency-labs/solidcraft#34054).
/// Without `merge_sewn` each of them stays a face of its own. With it (as [`untrim_face`] asks)
/// each that lies on the face's surface, so that the edge between them is a redundant join
/// (the kernel's `remove_topological_joins`, which never grows a tolerance), is merged into the
/// face first, the face keeping its own record, and the hole with it; asked for every hole, the
/// holes the merged faces bring are taken too, until no more merge. A face sewn into a hole
/// still taken away keeps its edges, which the untrimmed face no longer uses
/// (`DeleteInnerLoop` keeping the edges other faces use).
///
/// # Errors
/// Those of [`untrim_face`].
pub fn untrim_face_noted(
    body: &Body,
    order: &Order,
    face: usize,
    holes: Holes<'_>,
    outer: impl Into<Outer>,
    in_place: bool,
    merge_sewn: bool,
) -> Result<Untrimmed> {
    let outer = outer.into();
    let src = *order.faces.get(face).ok_or(Error::Argument)?;
    let along: Option<Vec<EdgeId>> = match holes {
        Holes::All => None,
        Holes::Along(edges) => {
            if edges.is_empty() && outer == Outer::Kept {
                return Err(Error::Argument);
            }
            let mut out = Vec::new();
            for &e in edges {
                out.push(*order.edges.get(e).ok_or(Error::Argument)?);
            }
            Some(out)
        }
    };
    run_on("untrim_face", &[("brep", body)], |k| {
        // the record's face and edges are the body's own: looked up in it, then mapped to
        // their copies (the copy numbers its entities as it builds them)
        let (mut whole, src, along, record_faces) = {
            let g = body.lock();
            if !g.face_list().contains(&src) {
                return Ok(Err(Error::Argument));
            }
            let (whole, map) = brep_copy_mapped(k, &g)?;
            let face = |e| match e {
                EntityRef::Face(f) => Some(f),
                _ => None,
            };
            let edge = |e| match e {
                EntityRef::Edge(x) => Some(x),
                _ => None,
            };
            let Some([src]) = copies_of(&map, &[src], EntityRef::Face, face)
                .and_then(|v| <[FaceId; 1]>::try_from(v).ok())
            else {
                return Ok(Err(Error::Argument));
            };
            let along = match &along {
                None => None,
                Some(edges) => match copies_of(&map, edges, EntityRef::Edge, edge) {
                    Some(e) => Some(e),
                    None => return Ok(Err(Error::Argument)),
                },
            };
            // in place, each record face's copy, to name the faces the untrim leaves free (none
            // named should a face have no copy)
            let record_faces = if in_place {
                copies_of(&map, &order.faces, EntityRef::Face, face).unwrap_or_default()
            } else {
                Vec::new()
            };
            (whole, src, along, record_faces)
        };
        // the holes taken away, as places among the face's inner loops (a copy out of the body
        // keeps its loops' order): all of them, or the one each edge lies on
        let inner_of = |b: &Brep, f: FaceId| -> solidcore::Result<Vec<LoopId>> {
            Ok(face_p2::loops(b, f, false, None)?
                .into_iter()
                .skip(1)
                .collect())
        };
        let source_inner = inner_of(&whole, src)?;
        let mut removed_at: Vec<usize> = Vec::new();
        match &along {
            None => removed_at.extend(0..source_inner.len()),
            Some(edges) => {
                for &e in edges {
                    let mut hit = None;
                    for (i, &l) in source_inner.iter().enumerate() {
                        if loop_edges(&whole, l)?.into_iter().flatten().any(|x| x == e) {
                            hit = Some(i);
                        }
                    }
                    let Some(i) = hit else {
                        return Ok(Err(Error::Argument));
                    };
                    if !removed_at.contains(&i) {
                        removed_at.push(i);
                    }
                }
            }
        }
        // the face to untrim, in the copy of the whole body or in a body of its own (its hole
        // edges lamina there)
        let (mut w, f) = if in_place {
            (whole, src)
        } else {
            let mut w = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
            w.set_tolerance(whole.tolerance());
            // through the merge, with both bodies' attributes in the notifications, so the
            // copy carries what its source's face and edges carry
            let copied = {
                let mut state = CopyNotifyState::with_attributes_of(&mut whole, &mut w)?;
                let this_face = |f: FaceId| notify_ref(EntityRef::Face(f));
                let copied = copy_faces_from(
                    k,
                    &mut whole,
                    &[src],
                    &mut w,
                    true,
                    &copy_source_ref,
                    &this_face,
                    &mut state.env(None),
                );
                state.restore_attributes(&mut whole, &mut w)?;
                copied
            };
            let copied = match copied {
                Ok((c, _)) => c,
                Err(e) => return Ok(Err(status(e))),
            };
            let [f] = copied.as_slice() else {
                return Ok(Err(Error::Empty));
            };
            w.refresh_cached_topology();
            (w, *f)
        };
        let loops = face_p2::loops(&w, f, false, None)?;
        let Some((_, inner)) = loops.split_first() else {
            return Ok(Err(Error::Unsupported("a face with no loop")));
        };
        if inner.len() != source_inner.len() {
            return Ok(Err(Error::Empty));
        }
        let mut removed: Vec<LoopId> = removed_at
            .iter()
            .filter_map(|&i| inner.get(i).copied())
            .collect();
        // in place, the faces that share an edge with the face, and those edges, before any
        // edit: whichever of them the untrim leaves without the face is named
        let mut sharing = if in_place {
            sharing_faces(&w, f)?
        } else {
            Vec::new()
        };
        if in_place && merge_sewn {
            removed = merge_sewn_holes(k, &mut w, f, &removed, along.is_none())?;
            // and the faces sewn to what the merged faces brought (their holes' edges)
            for (g, edges) in sharing_faces(&w, f)? {
                match sharing.iter_mut().find(|(x, _)| *x == g) {
                    Some((_, had)) => {
                        for e in edges {
                            if !had.contains(&e) {
                                had.push(e);
                            }
                        }
                    }
                    None => sharing.push((g, edges)),
                }
            }
        }
        let loops = face_p2::loops(&w, f, false, None)?;
        let Some((&outer_loop, inner)) = loops.split_first() else {
            return Ok(Err(Error::Unsupported("a face with no loop")));
        };
        let freed_from = |w: &Brep, now: FaceId| freed_faces(w, now, &sharing, &record_faces);
        if outer == Outer::Kept {
            // a hole still there is sewn to a face that stays apart, or lamina: then the face has
            // one region on both sides
            if in_place && !removed.is_empty() {
                if let Some(why) = parted_regions(&w, f)? {
                    return Ok(Err(Error::Unsupported(why)));
                }
            }
            let mut kept_for_others = false;
            for &l in &removed {
                for e in loop_edges(&w, l)?.into_iter().flatten() {
                    kept_for_others |= !edge::is_lamina(&w, e)?;
                }
                // in place, the edges a face sewn into the hole uses stay that face's
                let deleted = if in_place {
                    face_p1::delete_inner_loop_keeping_shared_edges_with_kernel_callbacks(
                        k, &mut w, f, l,
                    )
                } else {
                    face_p1::delete_inner_loop_with_kernel_callbacks(k, &mut w, f, l)
                };
                // (a stop passes; the kernel refuses an edge the face uses but through the loop)
                if native_failure(deleted)?.is_none() {
                    return Ok(Err(Error::Unsupported(
                        "a hole edge the face itself uses again",
                    )));
                }
            }
            w.refresh_cached_topology();
            if kept_for_others {
                // a face the hole alone joined to this one is a shell of its own
                if let Err(e) = split_disconnected_shells(k, &mut w) {
                    return Ok(Err(status(e)));
                }
                w.refresh_cached_topology();
            }
            let freed = freed_from(&w, f)?;
            return Ok(Ok((w, freed)));
        }
        // the outer boundary: the surface's parameter box (a free-form surface's own, an
        // analytic one's the span of the face)
        let Some(surf) = face_p2::surface(&w, f)?.cloned() else {
            return Ok(Err(Error::Unsupported("a face with no surface")));
        };
        let span = if matches!(surf.kind(), SurfaceKind::BSpline(_)) {
            surf.natural_uv_domain_with_nurb(k)?
        } else {
            match loop_uv_span(k, &mut w, outer_loop)? {
                Some(s) => s,
                None => return Ok(Err(Error::Unsupported("an outer loop with no box"))),
            }
        };
        // asked the full boundary, a cylinder, cone, sphere or torus grown where it closes: the face on
        // the whole of the grown surface; else a copy of the surface over the span
        let whole = match outer {
            Outer::Full => match grown_or_refused(closed_whole(k, &surf, &span, w.tolerance()))? {
                Ok(grown) => grown,
                Err(refused) => return Ok(Err(refused)),
            },
            Outer::Kept | Outer::Span => None,
        };
        let (copy, bx) = match whole {
            Some(grown) => {
                let bx = grown.natural_uv_domain_with_nurb(k)?;
                (grown, bx)
            }
            None => (surf.copy(k)?, span),
        };
        let mut kept = Vec::new();
        for &l in inner {
            if removed.contains(&l) {
                continue;
            }
            match pieces_of(&w, l)? {
                Some(p) => kept.push(p),
                None => return Ok(Err(Error::Unsupported("a hole edge with no curve"))),
            }
        }
        let was = upward(&w, f)?;
        let mut r = if in_place {
            None
        } else {
            let mut r = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
            r.set_tolerance(w.tolerance());
            Some(r)
        };
        let made = face_on(k, r.as_mut().unwrap_or(&mut w), copy, &bx);
        let mut nf = match made {
            Ok(nf) => nf,
            Err(e) => return Ok(Err(status(e))),
        };
        for hole in &kept {
            let done = match r.as_mut() {
                Some(r) => rebuild_hole(k, Some(&w), r, &mut nf, hole)?,
                None => rebuild_hole(k, None, &mut w, &mut nf, hole)?,
            };
            if let Err(e) = done {
                return Ok(Err(e));
            }
        }
        match r.as_mut() {
            Some(r) => copy_attributes(&w, EntityRef::Face(f), r, EntityRef::Face(nf))?,
            None => copy_attributes_within(&mut w, EntityRef::Face(f), EntityRef::Face(nf))?,
        }
        // the face faces the way the old one did
        let target: &mut Brep = r.as_mut().unwrap_or(&mut w);
        if let (Some(a), Some(b)) = (was, upward(target, nf)?) {
            if a != b {
                if let Err(e) = face_p1::flip_face_orientation(target, nf) {
                    return Ok(Err(status(e)));
                }
            }
        }
        if let Some(r) = r {
            return Ok(Ok((r, Vec::new())));
        }
        // the old face goes, with the edges and vertices only it used: an edit of the body,
        // which the kernel allows only in edit mode
        let editing = w.editing_enabled();
        w.set_editing_enabled(true);
        let deleted = with_kernel_callbacks(k, &mut w, |k, w, env| {
            let mut marks = Marks::default();
            let options = DeleteFaceOptions {
                delete_edges_vertices: true,
                ..DeleteFaceOptions::default()
            };
            delete_face(k, w, env, &mut marks, f, options)
        });
        w.set_editing_enabled(editing);
        w.refresh_cached_topology();
        if let Err(e) = deleted {
            return Ok(Err(status(e)));
        }
        let freed = freed_from(&w, nf)?;
        Ok(Ok((w, freed)))
    })
    .and_then(|r| {
        r.map(|(b, freed)| Untrimmed {
            body: Body::new(b),
            freed,
        })
    })
}

/// The faces of `b` other than `f` that share an edge with it, each with those edges.
fn sharing_faces(b: &Brep, f: FaceId) -> solidcore::Result<Vec<(FaceId, Vec<EdgeId>)>> {
    let mut out: Vec<(FaceId, Vec<EdgeId>)> = Vec::new();
    for l in face_p2::loops(b, f, false, None)? {
        for e in loop_edges(b, l)?.into_iter().flatten() {
            for g in edge::faces(b, e, None)? {
                if g == f {
                    continue;
                }
                match out.iter_mut().find(|(x, _)| *x == g) {
                    Some((_, edges)) => {
                        if !edges.contains(&e) {
                            edges.push(e);
                        }
                    }
                    None => out.push((g, vec![e])),
                }
            }
        }
    }
    Ok(out)
}

/// The record faces (indices into `record_faces`, the copies of the record's faces, ascending)
/// among `sharing` that are still faces of `b` but no longer share one of their edges with
/// `now`, the untrimmed face: the faces the untrim left with free edges. A face merged into
/// the untrimmed one is gone, and not named.
fn freed_faces(
    b: &Brep,
    now: FaceId,
    sharing: &[(FaceId, Vec<EdgeId>)],
    record_faces: &[FaceId],
) -> solidcore::Result<Vec<usize>> {
    let mut out = Vec::new();
    for (g, edges) in sharing {
        if b.face(*g).is_err() {
            continue;
        }
        let mut left = false;
        for &e in edges {
            if b.edge(e).is_ok() && !edge::faces(b, e, None)?.contains(&now) {
                left = true;
            }
        }
        if left {
            out.extend(record_faces.iter().position(|x| x == g));
        }
    }
    out.sort_unstable();
    Ok(out)
}

/// The refusal of a hole of a solid's face taken away in place where another face (the solid's
/// wall) uses its edges: it would open the solid.
pub const SOLID_IN_PLACE: &str =
    "taking a hole of a solid's face away in place (it would open the solid)";

/// The refusal of a hole of a closed sheet's face taken away in place where a face sewn into it
/// stays apart: that face, on the closed sheet's inside and outside until then, would lie on one
/// side of it alone.
pub const CLOSED_IN_PLACE: &str =
    "taking a hole of a closed surface's face away in place when a face sewn into it can't be merged in";

/// Why a hole of `f` that is still sewn to another face can't be taken away with the outer
/// boundary kept: `f` parts two regions of `b`, a solid's inside ([`SOLID_IN_PLACE`]) or a closed
/// sheet's ([`CLOSED_IN_PLACE`]) from the space round it, and the face left with free edges would
/// have one of them on each side, though the two meet round its free edges. `None` where `f` has one
/// region on both sides, as a sheet that is not closed has. Read of `f` alone: a body may hold
/// sheets, closed sheets and solids side by side. The infinite region is void in every body (the
/// kernel makes it so, and marks it so wherever it sets it); one the kernel is unsure of counts as
/// material.
fn parted_regions(b: &Brep, f: FaceId) -> solidcore::Result<Option<&'static str>> {
    let sides = face_p2::face_side_regions(b, f)?;
    let [x, y] = sides;
    if x == y {
        return Ok(None);
    }
    for r in sides.into_iter().flatten() {
        if b.region(r)?.is_void() != 1 {
            return Ok(Some(SOLID_IN_PLACE));
        }
    }
    Ok(Some(CLOSED_IN_PLACE))
}

/// Most rounds of [`merge_sewn_holes`]: each merges at least one face into the face, so a
/// body's face count bounds them; this caps a body of more.
const MAX_MERGE_ROUNDS: usize = 4096;

/// The faces other than `f` that use any of `edges`.
fn faces_of_edges(b: &Brep, edges: &[EdgeId], f: FaceId) -> solidcore::Result<Vec<FaceId>> {
    let mut out = Vec::new();
    for &e in edges {
        for g in edge::faces(b, e, None)? {
            if g != f && !out.contains(&g) {
                out.push(g);
            }
        }
    }
    Ok(out)
}

/// The kind of `f`'s surface (none for a face without one).
fn surface_kind(
    b: &Brep,
    f: FaceId,
) -> solidcore::Result<Option<std::mem::Discriminant<SurfaceKind>>> {
    Ok(face_p2::surface(b, f)?.map(|s| std::mem::discriminant(s.kind())))
}

/// The faces sewn into the holes `removed` of `f` (in place, in `b`) that lie on `f`'s surface,
/// merged into `f`: the kernel's `remove_topological_joins` on the holes' edges that other
/// faces use and the edges between those faces, then on their vertices; it removes an edge
/// only where it is a redundant join, and only where no tolerance grows. `f` keeps its record
/// (`DeleteEdge` keeps the face of the inner loop of the two). A merge that fails as an operation
/// may on its geometry, or that leaves `f` on a surface of another kind, is undone: those faces
/// stay, to be left free. A stop, an unported call or a defect of the port passes on
/// ([`native_failure`]).
/// Round after round until none merges; with `every`, the holes the
/// merged faces bring are taken too. Returns the holes of `f` to take away now: those holding
/// an edge asked for that is still there (with `every`, all of `f`'s inner loops).
fn merge_sewn_holes(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    removed: &[LoopId],
    every: bool,
) -> solidcore::Result<Vec<LoopId>> {
    let mut asked: Vec<EdgeId> = Vec::new();
    for &l in removed {
        asked.extend(loop_edges(b, l)?.into_iter().flatten());
    }
    let holes_now = |b: &Brep, asked: &[EdgeId]| -> solidcore::Result<Vec<LoopId>> {
        let mut out = Vec::new();
        for l in face_p2::loops(b, f, false, None)?.into_iter().skip(1) {
            let edges: Vec<EdgeId> = loop_edges(b, l)?.into_iter().flatten().collect();
            if every || edges.iter().any(|e| asked.contains(e)) {
                out.push(l);
            }
        }
        Ok(out)
    };
    let mut holes = removed.to_vec();
    for _ in 0..MAX_MERGE_ROUNDS {
        let mut sewn: Vec<EdgeId> = Vec::new();
        let mut ends: Vec<VertexId> = Vec::new();
        for &l in &holes {
            for e in loop_edges(b, l)?.into_iter().flatten() {
                if edge::is_lamina(b, e)? || sewn.contains(&e) {
                    continue;
                }
                sewn.push(e);
                if let (Some(v0), Some(v1)) = edge::start_end_vertices(b, e)? {
                    for v in [v0, v1] {
                        if !ends.contains(&v) {
                            ends.push(v);
                        }
                    }
                }
            }
        }
        if sewn.is_empty() {
            break;
        }
        // the edges between the faces sewn in, which they bring to the face as they merge (two
        // half discs filling one hole: their diameter); not an edge one shares with `f`
        // elsewhere, which bounds a hole that wasn't asked for (a tube from one hole to another)
        let fillers = faces_of_edges(b, &sewn, f)?;
        for &g in &fillers {
            for l in face_p2::loops(b, g, false, None)? {
                for e in loop_edges(b, l)?.into_iter().flatten() {
                    if sewn.contains(&e) {
                        continue;
                    }
                    let on = edge::faces(b, e, None)?;
                    if on.len() > 1 && on.iter().all(|x| fillers.contains(x)) {
                        sewn.push(e);
                        asked.push(e);
                        if let (Some(v0), Some(v1)) = edge::start_end_vertices(b, e)? {
                            for v in [v0, v1] {
                                if !ends.contains(&v) {
                                    ends.push(v);
                                }
                            }
                        }
                    }
                }
            }
        }
        let kind = surface_kind(b, f)?;
        // the joins first, the vertices they leave after: a vertex that won't join keeps the
        // faces merged. A merge that fails on its geometry (`native_failure`: a stop, an unported
        // call or a defect passes on) or that would leave the face on a surface of another kind
        // (the kernel may keep the sewn face's surface) is undone: those faces are left free.
        let editing = b.editing_enabled();
        b.set_editing_enabled(true);
        let joined = b.with_rollback(
            |b| {
                remove_topological_joins(k, b, &sewn, &[])?;
                b.refresh_cached_topology();
                Ok(b.face(f).is_ok() && surface_kind(b, f)? == kind)
            },
            |r| matches!(r, Ok(true)),
        );
        let joined = native_failure(joined);
        let ends: Vec<VertexId> = ends.into_iter().filter(|&v| b.vertex(v).is_ok()).collect();
        let vertices = if matches!(joined, Ok(Some(true))) && !ends.is_empty() {
            native_failure(remove_topological_joins(k, b, &[], &ends)).map(|_| ())
        } else {
            Ok(())
        };
        // (the edit mode as it was, whatever the kernel said)
        b.set_editing_enabled(editing);
        b.refresh_cached_topology();
        vertices?;
        let merged = match joined? {
            Some(true) => sewn.iter().any(|&e| b.edge(e).is_err()),
            _ => false,
        };
        holes = holes_now(b, &asked)?;
        if !merged {
            break;
        }
    }
    Ok(holes)
}

#[cfg(test)]
mod tests;
