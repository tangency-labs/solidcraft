//! Sewing and merging: a body's faces sewn along the vertices and edges that coincide within a
//! tolerance, then oriented; several bodies gathered into one and sewn ([`gather`], [`sew`]);
//! the edges one face uses ([`open_edges`]); and faces merged across the edges between them
//! ([`merge_faces`], [`merge_faces_with`]).
//!
//! A stitch is `SmBrep::StitchFaces` at the caller's tolerance, once, then
//! `SmBrep::OrientTrimmedSurfaces`: outward where the faces close into a solid, else only made to
//! agree across their shared edges. `StitchAndOrient` is not used: it caps the tolerance and
//! stitches a second time, so the caller's tolerance would not be the one that decides.
//!
//! `StitchFaces` glues an edge only to an edge one face uses: a sheet laid on edges two faces of
//! a solid already share (a cover over a box's top) is left beside the solid. Edges still lamina
//! after that pass are glued at the same tolerance to the edges they lie on whatever uses those
//! (`bAllowSpineEdges`), on a copy ([`close_onto_shared_edges`]), and the faces that gluing put
//! inside the material are removed. A face that was between two material regions before the
//! gluing (a partition the body came with) stays, and so do the edges of more than two faces
//! the body came with.
//!
//! **Closing a space.** Any space the gluing closes off from the outside becomes material: a cap
//! grows the solid, a lid fills a pocket. The kernel decides which closed spaces are material
//! (`StitchFaces` sets the void flags by nesting, alternating from the infinite region), and a
//! space reached from the outside through the sheet is material; the faces left between it and
//! the solid (the cube's top under a cap, a pocket's walls and floor under a lid) become
//! partitions the gluing made and are removed. The other reading, an enclosed cavity, would
//! leave the sheet void on both sides, a sheet face and not a solid. A space closed only
//! through material (a sheet inside a cavity) comes out void by the same parity: no new
//! material, so the manifold stitch's result is kept, reported not closed. A body that comes
//! in already closed but with no material region (a union of sheets glues them into a closed
//! shell and leaves every region void) gets the same nesting: the space it encloses is material.
//!
//! [`stitch`], [`merge_faces`] and [`merge_faces_with`] take their body by value and give the result: an application
//! that keeps its input copies it first ([`Body::copy`]); [`gather`] and [`sew`] copy their
//! bodies themselves and leave them unchanged. While a failure callback is installed, the body
//! is written before the call, so a failure reports it as it came in.

use std::collections::{BTreeMap, BTreeSet};

use solidcore::kernel::Kernel;
use solidcore::mass::integrator::properties::region_material;
use solidcore::query::brep::BrepQuery;
use solidcore::topology::brep::p1 as bl;
use solidcore::topology::brep::p1::SetRegionVoidType;
use solidcore::topology::brep::p2::{cover_widest_tolerance, is_manifold_solid, ArenaNotifyState};
use solidcore::topology::brep::p3::{
    brep_copy, brep_copy_mapped, delete_face, merge_brep, notify_serial, orient_trimmed_surfaces,
    topology_ref, with_kernel_callbacks, DeleteFaceOptions,
};
use solidcore::topology::brep::p4::{stitch_faces, stitch_faces_at_requested_tolerance};
use solidcore::topology::brep::p5::{
    find_and_set_infinite_region, remove_topological_edges_and_vertices,
    remove_topological_joins_between_curves,
};
use solidcore::topology::brep::validation::{validate_and_update_tolerances, CheckLevel};
use solidcore::topology::edgeuse::p1::edge_is_lamina;
use solidcore::topology::face::p2::{self as face_p2, face_side_regions};
use solidcore::topology::face::p4 as face_p4;
use solidcore::topology::topology_traverser::Marks;
use solidcore::topology::{edge, Brep, EdgeId, FaceId, FaceuseId, RegionId, VertexId};
use solidcore::EntityRef;

use crate::body::{finish, finish_under, Body, Contract, Expect, Proof};
use crate::error::status;
use crate::history::{self, History, Made};
use crate::order::{self, Order};
use crate::pick::{self, Miss};
use crate::session::{run_on, run_taking, with_body};
use crate::{Error, Result};

type Out<T> = std::result::Result<T, Error>;

/// Result of a stitch that also notes any picked open sheets left out because they divided a
/// closed body along shared edges ([`stitch_noted`], [`stitch_at_requested_tolerance_noted`]).
#[derive(Debug)]
pub struct Stitched {
    /// The sewn body.
    pub body: Body,
    /// Whether it closed into a solid (no lamina edge left and a manifold solid).
    pub closed: bool,
    /// Native face indices (ascending, in the input body's face order) of dividing sheets left
    /// out because an edge joins only two faces.
    pub left_out: Vec<usize>,
}

/// `body`'s faces sewn along the vertices and edges that coincide within `tolerance` (finite,
/// positive), then oriented; with whether the result is a closed solid (no lamina edge left and
/// a manifold solid). Where a sewn item's tolerance reaches 1000 times the body's, the body's
/// is raised to cover it ([`cover_widest_tolerance`]).
///
/// # Errors
/// [`Error::Argument`] for a tolerance that is not finite and positive; [`Error::Unsupported`]
/// where gluing the lamina edges onto shared edges would open the solid or leave a new edge
/// with more than two faces ([`close_onto_shared_edges`]); [`Error::UnsureRegion`] for a region
/// the kernel is unsure is material, where the second pass judges the gluing; the kernel's
/// status.
// The body is consumed: its B-rep is taken out under the kernel's lock.
#[allow(clippy::needless_pass_by_value)]
pub fn stitch(body: Body, tolerance: f64) -> Result<(Body, bool)> {
    let s = stitch_with(body, tolerance, true, false)?;
    Ok((s.body, s.closed))
}

/// [`stitch`], also reporting the native face indices of any dividing open sheets left out.
///
/// # Errors
/// Those of [`stitch`].
#[allow(clippy::needless_pass_by_value)]
pub fn stitch_noted(body: Body, tolerance: f64) -> Result<Stitched> {
    stitch_with(body, tolerance, true, false)
}

/// Sew a body with the requested tolerance as a hard pairing distance.
///
/// # Errors
/// Those of [`stitch`].
pub fn stitch_at_requested_tolerance(body: Body, tolerance: f64) -> Result<(Body, bool)> {
    let s = stitch_with(body, tolerance, true, true)?;
    Ok((s.body, s.closed))
}

/// [`stitch_at_requested_tolerance`], also reporting the native face indices of any dividing open
/// sheets left out.
///
/// # Errors
/// Those of [`stitch`].
pub fn stitch_at_requested_tolerance_noted(body: Body, tolerance: f64) -> Result<Stitched> {
    stitch_with(body, tolerance, true, true)
}

/// [`stitch`] without raising the body's tolerance to cover the widest sewn item
/// ([`cover_widest_tolerance`]): the body keeps the tolerances SMLib's own stitch gives it, as
/// Repair Part needs, which sews parts whose check already fails the tolerance-bound tests.
///
/// # Errors
/// Those of [`stitch`].
#[allow(clippy::needless_pass_by_value)]
pub fn stitch_uncovered(body: Body, tolerance: f64) -> Result<(Body, bool)> {
    let s = stitch_with(body, tolerance, false, false)?;
    Ok((s.body, s.closed))
}

/// [`stitch`], raising the body's tolerance over its widest item when `cover`.
/// Explicit Sew (`requested`) uses the gap limit rather than entity uncertainty in both passes.
#[allow(clippy::needless_pass_by_value)]
fn stitch_with(body: Body, tolerance: f64, cover: bool, requested: bool) -> Result<Stitched> {
    if !positive(tolerance) {
        return Err(Error::Argument);
    }
    if body.is_poisoned() {
        return Err(Error::Internal(
            "SmBrep::StitchFaces: the body was left unfinished by an earlier panic".into(),
        ));
    }
    run_taking("SmBrep::StitchFaces", &[("body", &body)], |k| {
        let mut b = std::mem::replace(&mut *body.lock(), Brep::new());
        let orig_faces = bl::faces(&b, None)?;
        let (orig_b, orig_map) = brep_copy_mapped(k, &b)?;
        let mut orig_idx_to_orig_face = Vec::new();
        let mut b_to_orig_idx = BTreeMap::new();
        for (idx, &f) in orig_faces.iter().enumerate() {
            b_to_orig_idx.insert(f, idx);
            let mapped = orig_map.get_at(Some(EntityRef::Face(f)))?;
            orig_idx_to_orig_face.push(match mapped {
                Some(EntityRef::Face(of)) => Some(of),
                _ => None,
            });
        }
        let mut current_closed_faces = closed_or_solid_faces(&b)?;
        let mut left_out = BTreeSet::new();
        let mut lamina = 0u32;
        let max_passes = orig_faces.len().min(32).saturating_add(1);
        for _ in 0..max_passes {
            let outcome = if requested {
                stitch_faces_at_requested_tolerance(k, &mut b, tolerance, false)
            } else {
                stitch_faces(k, &mut b, tolerance, None, false)
            };
            lamina = match outcome {
                Ok(o) => o.lamina_edges,
                Err(e) => return Ok(Err(status(e))),
            };
            if lamina == 0 {
                if let Err(e) = fill_closed_shell(k, &mut b) {
                    return Ok(Err(status(e)));
                }
                break;
            }
            match close_onto_shared_edges(
                k,
                b,
                tolerance,
                &mut lamina,
                requested,
                &current_closed_faces,
                &b_to_orig_idx,
            )? {
                Ok(CloseOutcome::Keep(next_b, newly)) => {
                    left_out.extend(newly);
                    b = *next_b;
                    break;
                }
                Ok(CloseOutcome::RemoveAndRestitch(newly)) => {
                    let prev_len = left_out.len();
                    left_out.extend(newly);
                    if left_out.len() == prev_len {
                        return Ok(Err(Error::Unsupported(
                            "gluing a sheet onto shared edges leaves a dividing sheet",
                        )));
                    }
                    let (mut fresh, fresh_map) = brep_copy_mapped(k, &orig_b)?;
                    let mut to_delete = Vec::new();
                    let mut next_map = BTreeMap::new();
                    for (idx, maybe_orig_f) in orig_idx_to_orig_face.iter().enumerate() {
                        let Some(orig_f) = *maybe_orig_f else {
                            continue;
                        };
                        if orig_b.face(orig_f).is_ok() {
                            if let Some(EntityRef::Face(ff)) =
                                fresh_map.get_at(Some(EntityRef::Face(orig_f)))?
                            {
                                if left_out.contains(&idx) {
                                    to_delete.push(ff);
                                } else {
                                    next_map.insert(ff, idx);
                                }
                            }
                        }
                    }
                    if let Err(e) = remove_faces(k, &mut fresh, to_delete) {
                        return Ok(Err(e));
                    }
                    current_closed_faces = closed_or_solid_faces(&fresh)?;
                    b_to_orig_idx = next_map;
                    b = fresh;
                }
                Err(e) => return Ok(Err(e)),
            }
        }
        let oriented = with_kernel_callbacks(k, &mut b, |k, b, env| {
            let mut marks = Marks::default();
            orient_trimmed_surfaces(k, b, env, &mut marks, true, lamina != 0, None)
        });
        if let Err(e) = oriented {
            return Ok(Err(status(e)));
        }
        if cover {
            if let Err(e) = cover_widest_tolerance(k, &mut b) {
                return Ok(Err(status(e)));
            }
        }
        b.refresh_cached_topology();
        let closed = lamina == 0 && is_manifold_solid(&b)?;
        Ok(Ok(Stitched {
            body: Body::new(b),
            closed,
            left_out: left_out.into_iter().collect(),
        }))
    })?
}

/// Copies of `bodies` put in one body, unsewn: the first copied, the others merged into it
/// ([`merge_brep`]). The bodies are unchanged; a body given twice is taken once. The body's own
/// tolerance is the smallest of theirs, whichever comes first (#31023): taking the first's, a
/// loose first body (a trimmed sheet's 0.01) left a tight one's items far under it, and the
/// check refused them; their items keep their own tolerances either way.
///
/// # Errors
/// [`Error::Argument`] for no body; [`Error::Empty`]; the kernel's.
pub fn gather(bodies: &[&Body]) -> Result<Body> {
    let inputs: Vec<(&'static str, &Body)> = bodies.iter().map(|b| ("brep", *b)).collect();
    let made = run_on("stitch::gather", &inputs, |k| {
        let Some((first, rest)) = bodies.split_first() else {
            return Ok(Err(Error::Argument));
        };
        let mut gathered = {
            let g = first.lock();
            brep_copy(k, &g)?
        };
        let mut tightest = gathered.tolerance();
        let mut taken: Vec<&Body> = vec![*first];
        for body in rest {
            if taken.iter().any(|t| std::ptr::eq(*t, *body)) {
                continue;
            }
            taken.push(*body);
            let mut copy = {
                let g = body.lock();
                brep_copy(k, &g)?
            };
            tightest = tightest.min(copy.tolerance());
            let serial = notify_serial(&mut k.context, &mut copy)?;
            let source_key = move |e| topology_ref(serial, e);
            with_kernel_callbacks(k, &mut gathered, |k, g, env| {
                merge_brep(k, env, g, &copy, &source_key, None, None, true)
            })?;
        }
        // The body's own value alone: every item keeps its tolerance in either order, and none
        // is under the tightest body's (a body's items are not under its own).
        if tightest.is_finite() && tightest > 0. && tightest < gathered.tolerance() {
            gathered.set_tolerance(tightest);
        }
        gathered.refresh_cached_topology();
        finish(k, gathered, Expect::FACES)
    })??;
    Ok(Body::new(made))
}

/// Several bodies sewn into one ([`sew`]).
#[derive(Debug)]
pub struct Sewn {
    /// The sewn body.
    pub body: Body,
    /// Whether it closed into a solid ([`stitch`]).
    pub closed: bool,
    /// Its edges still used by one face, as record edge indices of `body` ([`open_edges`]).
    pub open_edges: Vec<usize>,
}

/// Copies of `bodies` gathered into one body ([`gather`]) and sewn at `tolerance` ([`stitch`]),
/// with the edges left open. The bodies are unchanged.
///
/// # Errors
/// Those of [`gather`], [`stitch`] and [`open_edges`].
pub fn sew(bodies: &[&Body], tolerance: f64) -> Result<Sewn> {
    if !positive(tolerance) {
        return Err(Error::Argument);
    }
    let (body, closed) = stitch(gather(bodies)?, tolerance)?;
    let open_edges = open_edges(&body)?;
    Ok(Sewn {
        body,
        closed,
        open_edges,
    })
}

/// The record edge indices (in [`Body::to_record`]'s order) of `body`'s edges used by one face
/// once (`SmEdge::IsLamina`), ascending: the edges a sewing leaves open. An edge a face uses
/// twice (a seam) and an edge of two or more faces are not open. The order and the edges are
/// read in one call; the body is edited as [`Body::to_record`] edits it (each use given its UV
/// trim), its shape unchanged.
///
/// # Errors
/// Those of [`Body::to_record`]; the kernel's.
pub fn open_edges(body: &Body) -> Result<Vec<usize>> {
    body.with_record("stitch::open_edges", |b, _, order| {
        let mut open = Vec::new();
        for (i, &e) in order.edges.iter().enumerate() {
            if edge_is_lamina(b, e)? {
                open.push(i);
            }
        }
        Ok(open)
    })
}

/// A body with no lamina edge that is a manifold solid but has no material region (a closed
/// shell that came in already glued, such as a union of sheets) gets its void flags set by
/// nesting from the infinite region, as a stitch that closes the shell itself would: the space
/// the shell encloses becomes material. A body with a material region is left as it is.
fn fill_closed_shell(k: &mut Kernel, b: &mut Brep) -> solidcore::Result<()> {
    b.refresh_cached_topology();
    if !is_manifold_solid(b)? {
        return Ok(());
    }
    for r in bl::regions(b, None)? {
        if region_material(b, r)? {
            return Ok(());
        }
    }
    let old = b.editing_enabled();
    b.set_editing_enabled(false);
    let query = BrepQuery::of_brep(b);
    let r = find_and_set_infinite_region(k, b, &query, None, SetRegionVoidType::NestedSolid, None);
    b.set_editing_enabled(old);
    r
}

/// Whether `tolerance` is one a stitch takes: finite and positive.
fn positive(tolerance: f64) -> bool {
    tolerance.is_finite() && tolerance.partial_cmp(&0.0) == Some(std::cmp::Ordering::Greater)
}

/// Whether region `r` (a side's, `None` for a side with no region: void) is material
/// (`region_material`: a region the kernel is unsure of is refused).
fn material(b: &Brep, r: Option<RegionId>) -> solidcore::Result<bool> {
    r.map_or(Ok(false), |r| region_material(b, r))
}

/// The faces of `b` that already belong to a closed body before stitching: either bounding a
/// material region, or belonging to a connected component of faces with no lamina edges (such as
/// a closed surface body).
fn closed_or_solid_faces(b: &Brep) -> solidcore::Result<Vec<FaceId>> {
    let all_faces = bl::faces(b, None)?;
    let mut out = BTreeSet::new();
    for &f in &all_faces {
        let [r1, r2] = face_side_regions(b, f)?;
        if material(b, r1)? || material(b, r2)? {
            out.insert(f);
        }
    }
    let mut seen = BTreeSet::new();
    for &start in &all_faces {
        if !seen.insert(start) {
            continue;
        }
        let mut comp = vec![start];
        let mut cursor = 0;
        let mut has_lamina = false;
        while let Some(&f) = comp.get(cursor) {
            cursor += 1;
            for e in face_p4::edges(b, f, None, false, None)? {
                if edge_is_lamina(b, e)? {
                    has_lamina = true;
                }
                for other in edge::faces(b, e, None)? {
                    if seen.insert(other) {
                        comp.push(other);
                    }
                }
            }
        }
        if !has_lamina {
            out.extend(comp);
        }
    }
    Ok(out.into_iter().collect())
}

/// The faces of `b` with material on both sides (whether separating two material regions or
/// lying inside one).
fn faces_in_material(b: &Brep) -> solidcore::Result<Vec<FaceId>> {
    let mut inside = Vec::new();
    for f in bl::faces(b, None)? {
        if let [Some(r1), Some(r2)] = face_side_regions(b, f)? {
            if material(b, Some(r1))? && material(b, Some(r2))? {
                inside.push(f);
            }
        }
    }
    Ok(inside)
}

/// Faces of `c` that came into the stitch as open sheets (not in `solid_in_copy`, nor pre-existing
/// `partitions`), now have material on both sides, and form a sheet whose whole outline lies on
/// the body's edges (no lamina/free edge anywhere on the sheet, and at least one edge meeting
/// faces outside the sheet). A flap with a free edge inside is left alone.
fn dividing_faces(
    c: &Brep,
    partitions: &[FaceId],
    solid_in_copy: &BTreeSet<FaceId>,
) -> solidcore::Result<Vec<FaceId>> {
    let candidates: BTreeSet<FaceId> = faces_in_material(c)?
        .into_iter()
        .filter(|f| !partitions.contains(f) && !solid_in_copy.contains(f))
        .collect();
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for &start in &candidates {
        if !seen.insert(start) {
            continue;
        }
        let mut comp = vec![start];
        let mut cursor = 0;
        while let Some(&f) = comp.get(cursor) {
            cursor += 1;
            for e in face_p4::edges(c, f, None, false, None)? {
                let adj = edge::faces(c, e, None)?;
                if adj.iter().all(|g| candidates.contains(g)) {
                    for g in adj {
                        if seen.insert(g) {
                            comp.push(g);
                        }
                    }
                }
            }
        }
        let mut has_free_edge = false;
        let mut touches_body = false;
        for &f in &comp {
            for e in face_p4::edges(c, f, None, false, None)? {
                if edge_is_lamina(c, e)? {
                    has_free_edge = true;
                    break;
                }
                if edge::faces(c, e, None)?
                    .iter()
                    .any(|g| !candidates.contains(g))
                {
                    touches_body = true;
                }
            }
            if has_free_edge {
                break;
            }
        }
        if !has_free_edge && touches_body {
            out.extend(comp);
        }
    }
    Ok(out)
}

/// Number of lamina (single-face) edges in `b`.
fn lamina_edge_count(b: &Brep) -> solidcore::Result<u32> {
    let mut count = 0u32;
    for e in bl::edges(b, None)? {
        if edge_is_lamina(b, e)? {
            count = count.saturating_add(1);
        }
    }
    Ok(count)
}

/// The faces of `b` lying between two material regions.
fn faces_between_material(b: &Brep) -> solidcore::Result<Vec<FaceId>> {
    let mut inside = Vec::new();
    for f in bl::faces(b, None)? {
        if let [Some(r1), Some(r2)] = face_side_regions(b, f)? {
            if r1 != r2 && material(b, Some(r1))? && material(b, Some(r2))? {
                inside.push(f);
            }
        }
    }
    Ok(inside)
}

/// Each face use of `b` with whether the region on its side is material: a material region
/// is the union of the sides of the faces that bound it.
fn material_sides(b: &Brep) -> solidcore::Result<Vec<(FaceuseId, bool)>> {
    let mut sides = Vec::new();
    for f in bl::faces(b, None)? {
        let (x, y) = face_p2::faceuses(b, f)?;
        let [rx, ry] = face_side_regions(b, f)?;
        for (u, r) in [(x, rx), (y, ry)] {
            if let Some(u) = u {
                sides.push((u, material(b, r)?));
            }
        }
    }
    Ok(sides)
}

/// What a gluing did to the material, side by side against `before` ([`material_sides`]):
/// whether a side that was material is not now (a material region opened to the outside, or
/// a face use the gluing did not keep), and whether a side that was not material is now (a
/// space closed into a material region).
fn material_change(before: &[(FaceuseId, bool)], after: &Brep) -> solidcore::Result<(bool, bool)> {
    let now: BTreeMap<FaceuseId, bool> = material_sides(after)?.into_iter().collect();
    let (mut opened, mut closed) = (false, false);
    for &(u, was) in before {
        match now.get(&u) {
            Some(&is) => {
                opened |= was && !is;
                closed |= !was && is;
            }
            None => opened |= was,
        }
    }
    Ok((opened, closed))
}

/// The edges of `b` with more than two faces (`edge::is_spine`).
fn spine_edges(b: &Brep) -> solidcore::Result<Vec<EdgeId>> {
    let mut spines = Vec::new();
    for e in bl::edges(b, None)? {
        if edge::is_spine(b, e)? {
            spines.push(e);
        }
    }
    Ok(spines)
}

/// The faces `inside` of `b` are inside the part and removed (`DeleteFace(f, TRUE, TRUE)` with
/// the B-rep open for editing): their regions are joined, and their edges and vertices nothing
/// else uses go with them.
fn remove_faces(k: &mut Kernel, b: &mut Brep, inside: Vec<FaceId>) -> Out<()> {
    let editing = b.editing_enabled();
    b.set_editing_enabled(true);
    let mut deleted = Ok(());
    {
        let mut state = ArenaNotifyState::new(b);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        for f in inside {
            let options = DeleteFaceOptions {
                delete_edges_vertices: true,
                do_region_nesting: true,
                ..DeleteFaceOptions::default()
            };
            if let Err(e) = delete_face(k, b, &mut env, &mut marks, f, options) {
                deleted = Err(e);
                break;
            }
        }
    }
    b.set_editing_enabled(editing);
    b.refresh_cached_topology();
    deleted.map_err(status)
}

/// Outcome of [`close_onto_shared_edges`].
enum CloseOutcome {
    /// Result body (`b` unchanged or `c` closed) and original face indices of any dividing open
    /// sheets removed.
    Keep(Box<Brep>, Vec<usize>),
    /// Dividing open sheets were found, but `c` did not close cleanly here; remove these original
    /// face indices before the first pass and stitch the rest.
    RemoveAndRestitch(Vec<usize>),
}

/// `b`, stitched as a manifold with `lamina` edges left free, those glued at `tolerance` to the
/// edges they lie on whatever uses those (`StitchFaces` with `bAllowSpineEdges`), on a copy,
/// judged side by side: each face use's side material or not, before the gluing and after
/// ([`material_change`]):
/// - nothing glued: `b` as it is;
/// - a side that was material is not after (the gluing opens a material region to the
///   outside: a sheet with no sector between the faces at its rim), whatever else it closed:
///   refused, [`Error::Unsupported`];
/// - if any open sheet whose whole outline lies on the body's edges (not in `input_closed_faces`,
///   nor a partition the body came with, and with no free lamina edge inside) now has material on
///   both sides, note its original face indices and leave it out: remove it in `c` when `c` closes
///   cleanly, or ask the caller to remove it before the first pass and stitch the rest;
/// - no side that was not material is after (the sheet bounds nothing with the solid's
///   faces): `b` as the manifold stitch left it, its sheet's edges lamina, so the stitch reports
///   it not closed. Gluing onto shared edges is for closing a space; this is the contract, not a
///   fallback: nothing of the gluing is kept that the result does not say;
/// - otherwise the faces the gluing put between two material regions (those that were not
///   between two before it: a partition the body came with stays) are removed; an edge with
///   more than two faces that the body did not have before (one it came with, where a
///   partition meets the boundary, stays) is refused, [`Error::Unsupported`]; else the copy
///   is the result, with its count of lamina edges.
fn close_onto_shared_edges(
    k: &mut Kernel,
    b: Brep,
    tolerance: f64,
    lamina: &mut u32,
    requested: bool,
    input_closed_faces: &[FaceId],
    b_to_orig_idx: &BTreeMap<FaceId, usize>,
) -> solidcore::Result<Out<CloseOutcome>> {
    let (mut c, copy_map) = brep_copy_mapped(k, &b)?;
    let mut solid_in_copy = BTreeSet::new();
    for &f in input_closed_faces {
        if b.face(f).is_ok() {
            if let Some(EntityRef::Face(cf)) = copy_map.get_at(Some(EntityRef::Face(f)))? {
                solid_in_copy.insert(cf);
            }
        }
    }
    let mut copy_to_orig_idx = BTreeMap::new();
    for (&f, &orig_idx) in b_to_orig_idx {
        if b.face(f).is_ok() {
            if let Some(EntityRef::Face(cf)) = copy_map.get_at(Some(EntityRef::Face(f)))? {
                copy_to_orig_idx.insert(cf, orig_idx);
            }
        }
    }
    let sides = material_sides(&c)?;
    let partitions = faces_between_material(&c)?;
    let spines = spine_edges(&c)?;
    let stitched = if requested {
        stitch_faces_at_requested_tolerance(k, &mut c, tolerance, true)
    } else {
        stitch_faces(k, &mut c, tolerance, None, true)
    };
    let outcome = match stitched {
        Ok(o) => o,
        Err(e) => return Ok(Err(status(e))),
    };
    if outcome.stitched_edges == 0 {
        return Ok(Ok(CloseOutcome::Keep(Box::new(b), Vec::new())));
    }
    let (opened, closed) = material_change(&sides, &c)?;
    if opened {
        return Ok(Err(Error::Unsupported(
            "gluing a sheet onto shared edges would open the solid",
        )));
    }
    let dividers = dividing_faces(&c, &partitions, &solid_in_copy)?;
    if !dividers.is_empty() {
        let mut left_out: Vec<usize> = dividers
            .iter()
            .filter_map(|f| copy_to_orig_idx.get(f).copied())
            .collect();
        left_out.sort_unstable();
        left_out.dedup();
        if !closed || outcome.lamina_edges != 0 {
            return Ok(Ok(CloseOutcome::RemoveAndRestitch(left_out)));
        }
        let mut inside: Vec<FaceId> = faces_between_material(&c)?
            .into_iter()
            .filter(|f| !partitions.contains(f))
            .collect();
        for f in dividers {
            if !inside.contains(&f) {
                inside.push(f);
            }
        }
        if remove_faces(k, &mut c, inside).is_err()
            || spine_edges(&c)?.iter().any(|e| !spines.contains(e))
            || lamina_edge_count(&c)? != 0
        {
            return Ok(Ok(CloseOutcome::RemoveAndRestitch(left_out)));
        }
        *lamina = 0;
        return Ok(Ok(CloseOutcome::Keep(Box::new(c), left_out)));
    }
    if !closed {
        return Ok(Ok(CloseOutcome::Keep(Box::new(b), Vec::new())));
    }
    let inside = faces_between_material(&c)?
        .into_iter()
        .filter(|f| !partitions.contains(f))
        .collect();
    if let Err(e) = remove_faces(k, &mut c, inside) {
        return Ok(Err(e));
    }
    if spine_edges(&c)?.iter().any(|e| !spines.contains(e)) {
        return Ok(Err(Error::Unsupported(
            "gluing a sheet onto shared edges leaves a new edge of more than two faces",
        )));
    }
    *lamina = outcome.lamina_edges;
    Ok(Ok(CloseOutcome::Keep(Box::new(c), Vec::new())))
}

/// `body`'s faces merged across their edges (`SmBrep::RemoveTopologicalEdgesAndVertices`),
/// keeping record edges `keep` (`order`; none: the kernel decides every edge); then the result
/// contract: faces left, and a solid in gives a solid proved valid and facing out.
///
/// This is [`merge_faces_with`] keeping [`KeptEdges::Record`] under [`Contract::Proved`], its
/// tolerances as the merge leaves them. Unlike most families' plain calls, the plain merge
/// proves: it is the one SolidCraft's Offset Faces clean-up has always run.
///
/// # Errors
/// [`Error::Argument`] for an index past the edges; [`Error::Empty`], [`Error::NotSolidBecause`];
/// the kernel's status.
pub fn merge_faces(body: Body, order: &Order, keep: &[usize]) -> Result<Body> {
    let options = MergeOptions {
        contract: Contract::Proved,
        grow_tolerances: false,
    };
    match merge_faces_with(body, KeptEdges::Record { order, edges: keep }, options)? {
        Ok(b) => Ok(b),
        // a record index never misses: only a pick by points does
        Err(_) => Err(Error::Argument),
    }
}

/// Which edges [`merge_faces_with`] keeps. Every other edge between two faces the kernel may
/// merge across; an edge named twice is kept once, and naming none leaves every edge to the
/// kernel.
#[derive(Clone, Copy, Debug)]
pub enum KeptEdges<'a> {
    /// The edges at these indices in the body's record, through `order` (the conversion's).
    Record {
        /// The record's entities as the kernel's.
        order: &'a Order,
        /// Indices into the record's edges.
        edges: &'a [usize],
    },
    /// The edges at these indices in the body's native edge list, the order [`pick::edges`]
    /// answers in.
    Native(&'a [usize]),
    /// Per point, the edge nearest it within `tolerance`, by [`crate::pick`]'s rule, picked on
    /// the body as it comes in. The first point that picks no edge, or is ambiguous, ends the
    /// call with its [`Miss`] and nothing merged.
    Nearest {
        /// The points, each near the edge it keeps.
        points: &'a [[f64; 3]],
        /// How far a point may be from its edge: finite, positive and below
        /// [`pick::MAX_TOLERANCE`].
        tolerance: f64,
    },
}

/// How [`merge_faces_with`] tests its body and what it requires of its result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MergeOptions {
    /// What a solid body must give ([`Contract`]). [`Contract::Closed`] (the default): a
    /// closed manifold body gives a closed manifold body, by the topology test alone
    /// ([`Error::NotSolid`] if not). [`Contract::Proved`]: a body proved valid and facing out
    /// gives one ([`Error::NotSolidBecause`] naming the test the result fails if not).
    pub contract: Contract,
    /// Grow the result's tolerances to cover marginal edge/vertex, vertex/face and edge/face
    /// gaps before the contract tests it (`SmBrep::ValidateAndUpdateTolerances` at check level
    /// 2, which never shrinks one). A body that already passes is unchanged. A failure of the
    /// update is no refusal: the result goes on to the contract's test as the update left it.
    pub grow_tolerances: bool,
}

/// `body`'s faces merged across their edges (`SmBrep::RemoveTopologicalEdgesAndVertices`),
/// keeping the edges `keep` names; the result's tolerances grown if `options` asks; then the
/// result contract `options` chooses: faces left ([`Error::Empty`] if not), and a solid in
/// gives a solid. A pick by points that chooses no edge comes back as its [`Miss`]
/// (`Ok(Err(..))`).
///
/// # Errors
/// [`Error::Argument`] for an index past the edges, or for a point not finite or a pick
/// tolerance out of range ([`KeptEdges::Nearest`]); [`Error::Empty`]; [`Error::NotSolid`] or
/// [`Error::NotSolidBecause`] by the contract; [`Error::Internal`] for a body a panic left
/// unfinished; the kernel's status.
///
/// # Examples
///
/// Two boxes side by side, united, have their shared wall's faces merged back into one box:
///
/// ```
/// use solidcore_ops::boolean::{boolean, BooleanOp};
/// use solidcore_ops::stitch::{merge_faces_with, KeptEdges, MergeOptions};
/// use solidcore_ops::make_box;
///
/// let a = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
/// let b = make_box([1.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
/// let joined = boolean(a, b, BooleanOp::Union).unwrap().unwrap();
/// let merged = merge_faces_with(joined, KeptEdges::Native(&[]), MergeOptions::default())
///     .unwrap()
///     .unwrap();
/// assert_eq!(merged.counts().unwrap(), [6, 12, 8]);
/// ```
// The body is consumed: its B-rep is taken out under the kernel's lock.
#[allow(clippy::needless_pass_by_value)]
pub fn merge_faces_with(
    body: Body,
    keep: KeptEdges<'_>,
    options: MergeOptions,
) -> Result<std::result::Result<Body, Miss>> {
    let recorded = match keep {
        KeptEdges::Record { order, edges } => Some(
            edges
                .iter()
                .map(|&i| order::edge(order, i))
                .collect::<Result<Vec<_>>>()?,
        ),
        KeptEdges::Native(_) | KeptEdges::Nearest { .. } => None,
    };
    let near = match keep {
        KeptEdges::Nearest { points, tolerance } => {
            Some((pick::checked(points, tolerance)?, tolerance))
        }
        KeptEdges::Record { .. } | KeptEdges::Native(_) => None,
    };
    if body.is_poisoned() {
        return Err(Error::Internal(
            "SmBrep::RemoveTopologicalEdgesAndVertices: the body was left unfinished by an earlier panic"
                .into(),
        ));
    }
    run_taking(
        "SmBrep::RemoveTopologicalEdgesAndVertices",
        &[("body", &body)],
        |k| {
            let mut b = std::mem::replace(&mut *body.lock(), Brep::new());
            let kept = match (keep, recorded, near) {
                (_, Some(edges), _) => edges,
                (KeptEdges::Native(indices), _, _) => match native_edges(&b, indices) {
                    Some(kept) => kept,
                    None => return Ok(Err(Error::Argument)),
                },
                (_, _, Some((points, tolerance))) => {
                    match pick::edges_of(k, &b, &points, tolerance)? {
                        // a picked index is always in the list
                        Ok(each) => native_edges(&b, &each).unwrap_or_default(),
                        Err(m) => return Ok(Ok(Err(m))),
                    }
                }
                _ => Vec::new(),
            };
            let expect = match options.contract {
                Contract::Proved => Expect::of(k, &mut b)?,
                Contract::Closed => Expect::under(k, &mut b, Proof::default(), Contract::Closed)?,
            };
            let keep_edges = (!kept.is_empty()).then_some(kept.as_slice());
            if let Err(e) = remove_topological_edges_and_vertices(k, &mut b, keep_edges, None) {
                return Ok(Err(status(e)));
            }
            b.refresh_cached_topology();
            if options.grow_tolerances {
                // tolerances only grow; a failed update leaves the test below to judge
                let _ = validate_and_update_tolerances(
                    k,
                    &mut b,
                    false,
                    None,
                    CheckLevel::Level2 as u8,
                );
            }
            let made = match options.contract {
                Contract::Proved => finish(k, b, expect)?,
                Contract::Closed => finish_under(k, b, expect, Contract::Closed)?.map(|(b, _)| b),
            };
            Ok(made.map(|b| Ok(Body::new(b))))
        },
    )?
}

/// Most vertices one [`join_edges_at`] takes.
pub const MAX_JOINS: usize = 4096;

/// A copy of `body` with the two edges at each record vertex `vertices` names (`order`: the
/// record's) joined into one edge and the vertex taken out, with the result's history in its
/// record order: each face the one it was, a joined edge from both edges. Every other face,
/// edge and vertex stays as it is, and so does `body`.
///
/// What joins (the kernel's `remove_topological_joins_between_curves`, upstream's
/// `IsTopologicalVertex` and `RemoveTopologicalEdgesAndVertices` on those vertices alone, but
/// for the test that two curved edges meet at one parameter of their curves):
/// - only those two edges meet at the vertex, and it marks no pole or seam;
/// - they leave it in one direction, to the kernel's angle tolerance (`tol::ANG_TOL_DEG`);
/// - two straight edges lie in one line; two edges that are not both straight are pieces of
///   one curve, split at a point or sewn from two sheets with each curve held its own way (two
///   pieces of one arc): at any parameters they must agree to second order there, to within
///   the joined edge's tolerance over the shorter edge, so a line running tangent into an arc
///   stays two edges;
/// - each is the vertex of exactly two edges (a vertex that only marks a point on a face, a
///   vertex loop, is none);
/// - joining them grows no tolerance, nor does writing the result out (its history's export
///   builds the UV trims a use lacks, as [`Body::to_record`] does, which may raise an edge):
///   every edge and vertex keeps its tolerance.
///
/// For an application that sews a face along part of a longer edge: Surface Extend's side
/// lengthened along part of the edge of the face next to it (tangency-labs/solidcraft#30988)
/// joins that face's two edges where the side used to end, before the side is sewn to it again.
///
/// # Errors
/// [`Error::Argument`] for no vertices, more than [`MAX_JOINS`] or an index past the vertices;
/// [`Error::Unsupported`] where a vertex is not joined (any of the above does not hold); the
/// kernel's.
pub fn join_edges_at(body: &Body, order: &Order, vertices: &[usize]) -> Result<(Body, History)> {
    if vertices.is_empty() || vertices.len() > MAX_JOINS {
        return Err(Error::Argument);
    }
    let (result, mapped) = body.copy_with_order(order)?;
    let mut picked: Vec<VertexId> = Vec::with_capacity(vertices.len());
    for &i in vertices {
        let v = order::vertex(&mapped, i)?;
        if !picked.contains(&v) {
            picked.push(v);
        }
    }
    let before = with_body("join_edges_at", &result, |_, b| Ok(Some(tolerances(b))))?;
    let history = history::recorded(&result, &mapped, Made::Plain, || {
        let joined = with_body("join_edges_at", &result, |k, b| joined_at(k, b, &picked))?;
        if joined {
            Ok(())
        } else {
            Err(Error::Unsupported(
                "joining two edges at a vertex where they turn, or where more than two edges meet",
            ))
        }
    })?;
    // the history's export builds the UV trims a use lacks, which may raise its edge: checked
    // after it, on every edge and vertex the join kept
    let widened = with_body("join_edges_at", &result, |_, b| {
        Ok(before.as_ref().is_some_and(|before| widened(b, before)))
    })?;
    if widened {
        return Err(Error::Unsupported(
            "joining edges of a body whose written-out result widens an edge or a vertex",
        ));
    }
    Ok((result, history))
}

/// [`join_edges_at`]'s edit: the edges at each of `vertices` joined; whether every one was.
/// Each must be the vertex of exactly two edges, and each join takes one edge out: a vertex
/// that only marks a point on a face (a vertex loop), which the kernel's join deletes with its
/// loop, is no join.
fn joined_at(k: &mut Kernel, b: &mut Brep, vertices: &[VertexId]) -> solidcore::Result<bool> {
    b.refresh_cached_topology();
    for &v in vertices {
        if solidcore::topology::vertex::edges(b, v, None)?.len() != 2 {
            return Ok(false);
        }
    }
    let edges = b.edge_list().len();
    remove_topological_joins_between_curves(k, b, vertices)?;
    b.refresh_cached_topology();
    Ok(vertices.iter().all(|&v| b.vertex(v).is_err())
        && b.edge_list().len() + vertices.len() == edges)
}

/// The tolerances of a B-rep's edges and vertices, by id.
struct Tolerances {
    edges: Vec<(EdgeId, f64)>,
    vertices: Vec<(VertexId, f64)>,
}

/// The tolerances of `b`'s edges and vertices.
fn tolerances(b: &Brep) -> Tolerances {
    Tolerances {
        edges: b.edges().iter().map(|(e, r)| (e, r.tolerance)).collect(),
        vertices: b.vertices().iter().map(|(v, r)| (v, r.tolerance)).collect(),
    }
}

/// Whether an edge or vertex of `b` that `before` holds has a larger tolerance now.
fn widened(b: &Brep, before: &Tolerances) -> bool {
    before
        .edges
        .iter()
        .any(|&(e, t)| b.edge(e).is_ok_and(|r| r.tolerance > t))
        || before
            .vertices
            .iter()
            .any(|&(v, t)| b.vertex(v).is_ok_and(|r| r.tolerance > t))
}

/// The edges at `indices` in `b`'s native edge list, each once, in the order first named;
/// `None` for an index past the list.
fn native_edges(b: &Brep, indices: &[usize]) -> Option<Vec<EdgeId>> {
    let all = b.edge_list();
    let mut seen = vec![false; all.len()];
    let mut kept = Vec::with_capacity(indices.len());
    for &i in indices {
        let e = *all.get(i)?;
        if let Some(flag) = seen.get_mut(i) {
            if !*flag {
                *flag = true;
                kept.push(e);
            }
        }
    }
    Some(kept)
}

#[cfg(test)]
// The tests build their sheets and pick split points (an edge's middle); ops itself computes none.
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;
    use crate::boolean::{boolean, BooleanOp};
    use crate::measure::tests::kernel_order;
    use crate::{make_box, session};
    use solidcore::blend::fillet_executive::api::create_face_from_surface;
    use solidcore::geom::extent2d::Extent2d;
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::surface::plane::Plane;
    use solidcore::surface::surface::Surface;
    use solidcore::{Point3, Vec2};

    fn all_fixes() {
        session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
    }

    /// The cap of the box [0, 10]^2 x [10, 15], its bottom open: five planar faces, each its own
    /// face with its own edges, added to `b`.
    fn add_cap(k: &mut Kernel, b: &mut Brep) {
        type Side = ([f64; 3], [f64; 3], [f64; 3], [f64; 2]);
        let sides: [Side; 5] = [
            (
                [0.0, 0.0, 10.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [10.0, 5.0],
            ),
            (
                [0.0, 10.0, 10.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [10.0, 5.0],
            ),
            (
                [0.0, 0.0, 10.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
                [10.0, 5.0],
            ),
            (
                [10.0, 0.0, 10.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
                [10.0, 5.0],
            ),
            (
                [0.0, 0.0, 15.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [10.0, 10.0],
            ),
        ];
        for (o, u, v, [du, dv]) in sides {
            let p = Plane::new(
                Point3::new(o[0], o[1], o[2]),
                solidcore::Vec3::new(u[0], u[1], u[2]),
                solidcore::Vec3::new(v[0], v[1], v[2]),
                Vec2::new(1.0, 1.0),
                &Extent2d::from_bounds(0.0, 0.0, du, dv),
            );
            create_face_from_surface(k, b, &Surface::from(p)).unwrap();
        }
        b.refresh_cached_topology();
    }

    /// What a 10 mm cube is merged with before the cap goes on.
    #[derive(Clone, Copy)]
    enum Beside {
        Nothing,
        /// The cube [3, 7]^3 inside it, a second material region.
        Inner,
        /// The cube [10, 20] x [0, 10]^2 beside it: their shared face is a partition, whose
        /// rim edges at x = 10 have three faces each.
        Next,
    }

    /// A 10 mm cube, merged with `beside`, and the cap of [0, 10]^2 x [10, 15] laid on the
    /// cube's top edges.
    fn capped(beside: Beside) -> Body {
        session::run("capped", |k| {
            let mut b = create_box(k, Point3::ZERO, 10.0, 10.0, 10.0)?;
            let other = match beside {
                Beside::Nothing => None,
                Beside::Inner => Some(create_box(k, Point3::new(3.0, 3.0, 3.0), 4.0, 4.0, 4.0)?),
                Beside::Next => Some(create_box(
                    k,
                    Point3::new(10.0, 0.0, 0.0),
                    10.0,
                    10.0,
                    10.0,
                )?),
            };
            if let Some(c) = other {
                b = solidcore::boolean::api_brep::boolean_merge(k, b, c)?;
            }
            add_cap(k, &mut b);
            Ok(b)
        })
        .map(Body::new)
        .unwrap()
    }

    fn partitions(b: &Body) -> usize {
        faces_between_material(&b.lock()).unwrap().len()
    }

    /// The cap's rim lies on the cube's top edges, which two faces already share: the second
    /// pass glues it there, closing the space under it, and the cube's top, now inside, goes: a
    /// 10 x 10 x 15 box.
    #[test]
    fn a_cap_on_a_cube_s_top_edges_closes_into_one_box() {
        all_fixes();
        let b = capped(Beside::Nothing);
        assert_eq!(b.counts().unwrap()[0], 11);
        let (s, closed) = stitch(b, 1e-6).unwrap();
        assert!(closed);
        assert_eq!(s.counts().unwrap(), [10, 20, 12]);
        assert!((s.volume(1e-8).unwrap() - 1500.0).abs() < 1e-6);
    }

    /// A partition the body came with (the inner cube's six faces, between it and the rest of
    /// the cube, both material) survives the second pass; only the face the gluing put inside
    /// (the cube's top) goes. Before: 6 + 6 + 5 faces, 6 of them partitions; after: 16, the same
    /// 6 partitions.
    #[test]
    fn a_partition_the_body_came_with_survives_the_stitch() {
        all_fixes();
        let b = capped(Beside::Inner);
        assert_eq!(b.counts().unwrap()[0], 17);
        assert_eq!(partitions(&b), 6);
        let (s, _) = stitch(b, 1e-6).unwrap();
        assert_eq!(s.counts().unwrap()[0], 16, "{:?}", s.counts());
        assert_eq!(partitions(&s), 6);
    }

    /// A lid laid on a blind pocket's rim (the 10 mm cube less [3, 7]^2 x [5, 10], 920 mm^3)
    /// closes the pocket off from the outside: it becomes material, its walls and floor go,
    /// and the lid is part of the top: one closed 1000 mm^3 box.
    #[test]
    fn a_lid_on_a_pocket_s_rim_fills_the_pocket() {
        all_fixes();
        let a = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let t = make_box([3.0, 3.0, 5.0], [4.0, 4.0, 6.0]).unwrap();
        let b = boolean(a, t, BooleanOp::Subtract).unwrap().unwrap();
        assert!((b.volume(1e-8).unwrap() - 920.0).abs() < 1e-6);
        assert_eq!(b.counts().unwrap()[0], 11);
        session::run("lid", |k| {
            let mut g = b.lock();
            let p = Plane::new(
                Point3::new(3.0, 3.0, 10.0),
                solidcore::Vec3::new(1.0, 0.0, 0.0),
                solidcore::Vec3::new(0.0, 1.0, 0.0),
                Vec2::new(1.0, 1.0),
                &Extent2d::from_bounds(0.0, 0.0, 4.0, 4.0),
            );
            create_face_from_surface(k, &mut g, &Surface::from(p))?;
            g.refresh_cached_topology();
            Ok(())
        })
        .unwrap();
        let (s, closed) = stitch(b, 1e-6).unwrap();
        assert!(closed);
        assert_eq!(s.counts().unwrap(), [7, 16, 12]);
        assert!((s.volume(1e-8).unwrap() - 1000.0).abs() < 1e-6);
    }

    /// Edges of more than two faces the body came with (where the partition between two
    /// merged cubes meets their boundary) are not the gluing's: the cap over the first cube
    /// is glued, the first cube's top goes, the partition stays. Before: 11 + 5 faces, one
    /// partition, four edges of three faces; after: 15 faces, the same partition.
    #[test]
    fn edges_of_three_faces_the_body_came_with_do_not_refuse_the_stitch() {
        all_fixes();
        let b = capped(Beside::Next);
        assert_eq!(b.counts().unwrap()[0], 16);
        assert_eq!(partitions(&b), 1);
        assert_eq!(spine_edges(&b.lock()).unwrap().len(), 4);
        let (s, _) = stitch(b, 1e-6).unwrap();
        assert_eq!(s.counts().unwrap()[0], 15, "{:?}", s.counts());
        assert_eq!(partitions(&s), 1);
        assert!((s.volume(1e-8).unwrap() - 2500.0).abs() < 1e-6);
    }

    /// The gluing is judged side by side: a material side that is not material after it is
    /// an opened solid, whatever new material it closed (the region counts can still rise).
    /// Here the first cube's region is made void after a gluing that closed the cap's space:
    /// there are as many material regions as before, but the cube's sides were opened.
    #[test]
    fn a_material_side_lost_is_an_opened_solid_whatever_the_counts() {
        all_fixes();
        let b = capped(Beside::Inner);
        session::run("judge", |k| {
            let mut c = brep_copy(k, &b.lock())?;
            let before = material_sides(&c)?;
            stitch_faces(k, &mut c, 1e-6, None, true)?;
            assert_eq!(material_change(&before, &c)?, (false, true));
            // the outer cube's region (not the inner cube's, not the cap's) made void: the
            // region beside its face at x = 0
            let infinite = c.infinite_region();
            let side = bl::faces(&c, None)?
                .into_iter()
                .find(|&f| {
                    solidcore::query::api_queries::face_bounding_box(k, &c, f, true)
                        .is_ok_and(|x| x.max().x < 1e-9)
                })
                .unwrap();
            let outer = face_side_regions(&c, side)?
                .into_iter()
                .flatten()
                .find(|&r| Some(r) != infinite)
                .unwrap();
            c.region_mut(outer)?.set_is_void(1);
            assert_eq!(material_change(&before, &c)?, (true, true));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn two_boxes_side_by_side_merge_into_one_box() {
        all_fixes();
        let a = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let b = make_box([1.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let u = boolean(a, b, BooleanOp::Union).unwrap().unwrap();
        let order = kernel_order(&u);
        let m = merge_faces(u, &order, &[]).unwrap();
        assert_eq!(m.counts().unwrap(), [6, 12, 8]);
        assert!((m.volume(1e-8).unwrap() - 2.0).abs() < 1e-9);
        let c = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let order = kernel_order(&c);
        assert_eq!(merge_faces(c, &order, &[99]).unwrap_err(), Error::Argument);
    }

    /// Kept edges stay: a 2 mm cube imprinted across x = 1 has its four side faces split
    /// there (10 faces); merged keeping the four edges at x = 1 it stays so, merged keeping
    /// none it is the cube again.
    #[test]
    fn merge_faces_keeps_the_record_edges_it_is_given() {
        all_fixes();
        let cut = || {
            let body = make_box([0.0, 0.0, 0.0], [2.0, 2.0, 2.0]).unwrap();
            let tool = make_box([1.0, -1.0, -1.0], [4.0, 4.0, 4.0]).unwrap();
            crate::boolean::imprint(body, tool).unwrap().0
        };
        let u = cut();
        assert_eq!(u.counts().unwrap()[0], 10);
        let order = kernel_order(&u);
        let across: Vec<usize> = {
            let k = u.lock();
            order
                .edges
                .iter()
                .enumerate()
                .filter(|&(_, &e)| {
                    let x = edge::vertices(&k, e, None).unwrap();
                    x.len() == 2
                        && x.iter().all(|v| {
                            v.is_some_and(|v| (k.vertex(v).unwrap().point.x - 1.0).abs() < 1e-12)
                        })
                })
                .map(|(i, _)| i)
                .collect()
        };
        assert_eq!(across.len(), 4, "the cut's four edges");
        let kept = merge_faces(u, &order, &across).unwrap();
        assert_eq!(kept.counts().unwrap(), [10, 20, 12]);
        let u = cut();
        let order = kernel_order(&u);
        assert_eq!(
            merge_faces(u, &order, &[]).unwrap().counts().unwrap(),
            [6, 12, 8]
        );
    }

    /// The same kept edges named three ways give the same body: by record index, by native
    /// index, and by a point at each edge's midpoint. A point near no edge comes back as its
    /// miss, an index past the edges as [`Error::Argument`], and the closed contract with
    /// tolerances grown keeps the same faces.
    #[test]
    fn merge_faces_with_keeps_the_same_edges_by_index_or_point() {
        all_fixes();
        let cut = || {
            let body = make_box([0.0, 0.0, 0.0], [2.0, 2.0, 2.0]).unwrap();
            let tool = make_box([1.0, -1.0, -1.0], [4.0, 4.0, 4.0]).unwrap();
            crate::boolean::imprint(body, tool).unwrap().0
        };
        let u = cut();
        let order = kernel_order(&u);
        let (record, native, mids): (Vec<usize>, Vec<usize>, Vec<[f64; 3]>) = {
            let k = u.lock();
            let list = k.edge_list().to_vec();
            let mut record = Vec::new();
            let mut native = Vec::new();
            let mut mids = Vec::new();
            for (i, &e) in order.edges.iter().enumerate() {
                let x = edge::vertices(&k, e, None).unwrap();
                let ends: Vec<_> = x
                    .iter()
                    .flatten()
                    .map(|&v| k.vertex(v).unwrap().point)
                    .collect();
                if ends.len() == 2 && ends.iter().all(|p| (p.x - 1.0).abs() < 1e-12) {
                    record.push(i);
                    native.push(list.iter().position(|&n| n == e).unwrap());
                    mids.push([
                        1.0,
                        (ends[0].y + ends[1].y) / 2.0,
                        (ends[0].z + ends[1].z) / 2.0,
                    ]);
                }
            }
            (record, native, mids)
        };
        assert_eq!(record.len(), 4, "the cut's four edges");
        let proved = MergeOptions {
            contract: Contract::Proved,
            grow_tolerances: false,
        };
        let by_record = merge_faces_with(
            cut(),
            KeptEdges::Record {
                order: &order,
                edges: &record,
            },
            proved,
        )
        .unwrap()
        .unwrap();
        let by_native = merge_faces_with(cut(), KeptEdges::Native(&native), proved)
            .unwrap()
            .unwrap();
        let near = KeptEdges::Nearest {
            points: &mids,
            tolerance: 1e-3,
        };
        let by_point = merge_faces_with(cut(), near, proved).unwrap().unwrap();
        let bytes = |b: &Body| b.to_smb(false).unwrap();
        assert_eq!(by_record.counts().unwrap(), [10, 20, 12]);
        assert_eq!(bytes(&by_native), bytes(&by_record));
        assert_eq!(bytes(&by_point), bytes(&by_record));
        let far = KeptEdges::Nearest {
            points: &[[50.0, 50.0, 50.0]],
            tolerance: 1e-3,
        };
        assert_eq!(
            merge_faces_with(cut(), far, proved).unwrap().unwrap_err(),
            Miss::None(0)
        );
        assert_eq!(
            merge_faces_with(cut(), KeptEdges::Native(&[usize::MAX]), proved).unwrap_err(),
            Error::Argument
        );
        let closed = MergeOptions {
            contract: Contract::Closed,
            grow_tolerances: true,
        };
        let grown = merge_faces_with(cut(), KeptEdges::Native(&native), closed)
            .unwrap()
            .unwrap();
        assert_eq!(grown.counts().unwrap(), [10, 20, 12]);
    }

    /// #16866, #15715, #15661: a rod of radius 6 threaded M12 x 1.75 (cut by the screw sweep of
    /// a 60-degree groove: root flat P/4 wide at radius 6 - 5H/8, H = sqrt(3)/2 P, flanks out
    /// past the crest), then merged as SolidCraft cleans a body up before Offset Faces. The
    /// sweep's root wall is a cylinder in half-turn faces, each on its own cylinder turned half
    /// a turn from the last: merged, a face takes in the next one across its surface's seam.
    /// The merged face keeps a seam, as a face on a periodic surface has it (WR-599): without
    /// it, its loop's UV trims jumped by the period and the check found the loop's orientation
    /// wrong. The merge leaves a valid solid of the same volume.
    #[test]
    fn a_thread_s_root_merged_across_its_seam_stays_valid() {
        use crate::CheckLevel;
        all_fixes();
        let pitch = 1.75;
        // H = sqrt(3)/2 P = 1.5155444566227676; the root at 6 - 5H/8, the profile out at
        // 6 + P/20; a flank's rise across them (out - root) tan 30 degrees.
        let (root, out) = (5.0527847146107705, 6.0875);
        let flank = 0.5973931485540923;
        let (low, high) = (-pitch - pitch / 8.0, -pitch + pitch / 8.0);
        let corners = [
            [0.0, root, low],
            [0.0, out, low - flank],
            [0.0, out, high + flank],
            [0.0, root, high],
        ];
        let groove: Vec<crate::sweep::Curve> = (0..4)
            .map(|i| crate::sweep::Curve::Line {
                start: corners[i],
                end: corners[(i + 1) % 4],
            })
            .collect();
        // two pitches of rod (z 0 to 3.5); the groove from z -2.6 to 5.2, past both ends
        let tool = crate::sweep::screw_sweep(
            &groove,
            [0.0, 0.0, -pitch],
            [0.0, 0.0, 1.0],
            pitch,
            3.5,
            None,
            pitch / 1e4,
        )
        .unwrap();
        let rod = crate::make_cylinder([0.0; 3], 6.0, 2.0 * pitch).unwrap();
        let cut = boolean(rod, tool, BooleanOp::Subtract).unwrap().unwrap();
        assert!(cut.check(CheckLevel::All).unwrap().is_valid());
        // each volume within its relative accuracy: the two agree within twice it
        let accuracy = 1e-8;
        let volume = cut.volume(accuracy).unwrap();
        let order = kernel_order(&cut);
        let merged = merge_faces(cut, &order, &[]).unwrap();
        let report = merged.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{report}");
        // Faces: the two caps; the crest (the rod's own cylinder) in its 3 turn pieces, apart
        // at the rod's seam; the flanks in the 10 pieces the sweep made, cut to the rod; the
        // root's 6 half-turn faces merged in pairs, each pair kept apart from the next at the
        // kept surface's seam: 3. 2 + 3 + 10 + 3 = 18. Edges, by the faces they join: flank
        // and flank 8, flank and crest 14, flank and root 14, flank and cap 4, crest and cap
        // 2, root and cap 4, and the seams, 2 on the crest and 2 completed on the root: 50.
        // One shell of faces with one loop each: V = 2 - F + E = 34.
        assert_eq!(merged.counts().unwrap(), [18, 50, 34]);
        // The completed seams: the axial edges between two root faces (their ends on the
        // root's radius within the edge's tolerance) lie on both faces' surfaces within that
        // tolerance, every sample's distance with its proved rounding bound.
        let order = kernel_order(&merged);
        let seams: Vec<(usize, Vec<usize>, f64)> = {
            let g = merged.lock();
            order
                .edges
                .iter()
                .enumerate()
                .filter_map(|(i, &e)| {
                    let tol = g.edge(e).unwrap().tolerance;
                    let ends: Vec<_> = edge::vertices(&g, e, None)
                        .unwrap()
                        .into_iter()
                        .flatten()
                        .map(|v| g.vertex(v).unwrap().point)
                        .collect();
                    let [a, b] = ends.as_slice() else { return None };
                    let (dx, dy) = (a.x - b.x, a.y - b.y);
                    let axial = dx * dx + dy * dy <= tol * tol;
                    // |r - root| <= tol, squared
                    let on_root = [a, b].iter().all(|p| {
                        let r2 = p.x * p.x + p.y * p.y;
                        (root - tol) * (root - tol) <= r2 && r2 <= (root + tol) * (root + tol)
                    });
                    let faces: Vec<usize> = edge::faces(&g, e, None)
                        .unwrap()
                        .iter()
                        .map(|f| order.faces.iter().position(|x| x == f).unwrap())
                        .collect();
                    (axial && on_root).then_some((i, faces, tol))
                })
                .collect()
        };
        assert_eq!(seams.len(), 2, "the root's two completed seams");
        for (e, faces, tol) in seams {
            assert_eq!(faces.len(), 2);
            for f in faces {
                for s in merged.edge_face_gap_samples(&order, e, f).unwrap() {
                    let gap = s.distance.value + s.distance.bound;
                    assert!(gap <= tol, "seam {e} is {gap} off face {f}");
                }
            }
        }
        let merged_volume = merged.volume(accuracy).unwrap();
        assert!(
            (merged_volume - volume).abs() <= 2.0 * accuracy * volume,
            "{merged_volume} != {volume}"
        );
    }

    /// The square sheet [0, 10]^2 in z = 0 (one face, four edges, four vertices), each edge
    /// `split` (by its index in the kernel's list) cut at the middle of its interval: a vertex
    /// put there, on the edge's own line. With the record indices of those vertices.
    fn square(split: &[usize]) -> (Body, Vec<usize>) {
        square_edited(split, |_, _| {})
    }

    /// [`square`], its B-rep then edited by `edit` before it is made a body.
    fn square_edited(
        split: &[usize],
        edit: impl FnOnce(&mut Kernel, &mut Brep),
    ) -> (Body, Vec<usize>) {
        let mut k = Kernel::default();
        let p = Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            solidcore::Vec3::new(1.0, 0.0, 0.0),
            solidcore::Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 10.0, 10.0),
        );
        let (mut b, _) =
            solidcore::topology::brep::sheet::sheet_on(&mut k, Surface::from(p), 1e-6).unwrap();
        let edges = b.edge_list().to_vec();
        let corners = b.vertex_list().to_vec();
        for &i in split {
            let e = edges[i];
            let t = b.edge(e).unwrap().interval.mid();
            b.set_editing_enabled(true);
            with_kernel_callbacks(&mut k, &mut b, |k, b, env| {
                solidcore::topology::brep::p9::make_vertex_split_edge(
                    k,
                    b,
                    e,
                    t,
                    env,
                    &crate::split::curve_ref,
                )
            })
            .unwrap();
            b.set_editing_enabled(false);
            b.refresh_cached_topology();
        }
        edit(&mut k, &mut b);
        b.refresh_cached_topology();
        let sheet = Body::new(b);
        let cut = sheet
            .own_order()
            .vertices
            .iter()
            .enumerate()
            .filter(|(_, v)| !corners.contains(v))
            .map(|(i, _)| i)
            .collect();
        (sheet, cut)
    }

    /// A corner of the square, where its two edges turn, is no join: refused, the sheet as it
    /// was. No vertex, or one past the list, is a bad ask.
    #[test]
    fn a_corner_where_the_edges_turn_is_not_joined() {
        all_fixes();
        let (sheet, _) = square(&[]);
        let order = sheet.own_order();
        assert_eq!(sheet.counts().unwrap(), [1, 4, 4]);
        assert!(matches!(
            join_edges_at(&sheet, &order, &[0]),
            Err(Error::Unsupported(_))
        ));
        assert_eq!(
            join_edges_at(&sheet, &order, &[]).err(),
            Some(Error::Argument)
        );
        assert_eq!(
            join_edges_at(&sheet, &order, &[99]).err(),
            Some(Error::Argument)
        );
        assert_eq!(sheet.counts().unwrap(), [1, 4, 4]);
    }

    /// A vertex that only marks a point inside the square (a vertex loop) has no two edges to
    /// join: refused, the loop kept. (The kernel's join deletes such a vertex with its loop, and
    /// the vertex gone read as a join.)
    #[test]
    fn a_point_on_the_face_is_no_join() {
        use solidcore::nurbs::b_spline_surface_n_lib::p2::OrientType;
        all_fixes();
        let (sheet, point) = square_edited(&[], |k, b| {
            let face = b.face_list()[0];
            b.set_editing_enabled(true);
            with_kernel_callbacks(k, b, |_, b, env| {
                solidcore::topology::brep::p9::make_vertex_loop(
                    b,
                    face,
                    Point3::new(5.0, 5.0, 0.0),
                    OrientType::Opposite,
                    env,
                )
            })
            .unwrap();
            b.set_editing_enabled(false);
        });
        assert_eq!(sheet.counts().unwrap(), [1, 4, 5]);
        assert_eq!(point.len(), 1);
        let order = sheet.own_order();
        assert!(matches!(
            join_edges_at(&sheet, &order, &point),
            Err(Error::Unsupported(_))
        ));
        assert_eq!(sheet.counts().unwrap(), [1, 4, 5]);
    }

    /// A square cut on one side, another side (two corners its ends) without its UV trims and its
    /// line lifted 1e-5 off the plane, the sheet's tolerance 1e-6: joining the cut side again
    /// touches no other edge, but writing the result out builds the lifted side's trims and
    /// raises it. Refused: every edge and vertex keeps its tolerance.
    #[test]
    fn a_join_whose_written_result_widens_another_edge_is_refused() {
        use solidcore::curve::curve::Curve;
        use solidcore::curve::line::Line;
        all_fixes();
        let corners = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(10.0, 10.0, 0.0),
            Point3::new(0.0, 10.0, 0.0),
        ];
        let (sheet, cut) = square_edited(&[0], |k, b| {
            let ends = |b: &Brep, e: EdgeId| {
                let [a, z] = b.edge(e).unwrap().vertices;
                [b.vertex(a).unwrap().point, b.vertex(z).unwrap().point]
            };
            let side = b
                .edge_list()
                .iter()
                .copied()
                .find(|&e| ends(b, e).iter().all(|p| corners.contains(p)))
                .unwrap();
            let [a, z] = ends(b, side);
            let line = Curve::from(Line::from_points(
                Point3::new(a.x, a.y, 1e-5),
                Point3::new(z.x, z.y, 1e-5),
                3,
            ));
            // its old curve and, through the change notification, its uses' UV trims deleted
            b.set_editing_enabled(true);
            with_kernel_callbacks(k, b, |_, b, env| {
                edge::replace_3d_curve(b, side, Some(line), env)
            })
            .unwrap();
            b.set_editing_enabled(false);
            for eu in b.edge(side).unwrap().edgeuses.clone() {
                b.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
            }
        });
        assert_eq!(sheet.counts().unwrap(), [1, 5, 5]);
        let order = sheet.own_order();
        assert!(matches!(
            join_edges_at(&sheet, &order, &cut),
            Err(Error::Unsupported(_))
        ));
        assert_eq!(sheet.counts().unwrap(), [1, 5, 5]);
    }

    /// A straight edge cut in two is joined back where it was cut: one face (kept, the sheet's
    /// own), four edges, four vertices; the joined edge comes from both pieces, every other
    /// edge from itself. Two cut edges are joined in one call. The sheet itself is unchanged.
    #[test]
    fn a_straight_edge_cut_in_two_is_joined_again() {
        all_fixes();
        let (sheet, cut) = square(&[0]);
        assert_eq!(sheet.counts().unwrap(), [1, 5, 5]);
        let order = sheet.own_order();
        assert_eq!(cut.len(), 1);
        let (joined, history) = join_edges_at(&sheet, &order, &cut).unwrap();
        assert_eq!(joined.counts().unwrap(), [1, 4, 4]);
        assert_eq!(sheet.counts().unwrap(), [1, 5, 5]);
        assert_eq!(history.faces.len(), 1);
        assert_eq!(history.faces[0].origins, vec![history::FaceOrigin::Face(0)]);
        let mut from: Vec<usize> = history.edges.iter().map(Vec::len).collect();
        from.sort_unstable();
        assert_eq!(from, vec![1, 1, 1, 2], "{:?}", history.edges);

        let (two, cut) = square(&[0, 2]);
        assert_eq!(two.counts().unwrap(), [1, 6, 6]);
        let order = two.own_order();
        assert_eq!(cut.len(), 2);
        let (joined, _) = join_edges_at(&two, &order, &cut).unwrap();
        assert_eq!(joined.counts().unwrap(), [1, 4, 4]);
    }

    /// #40160: a sheet whose whole outline lies on the body's shared edges and divides a closed
    /// body (two stacked cylinders with a disc across their join, or a box of flat sheets with a
    /// middle divider) is left out and reported in `left_out` in every input order while building
    /// the exact closed solid. A partial flap with a free edge inside is left alone (not in
    /// `left_out`).
    #[test]
    fn a_sheet_dividing_a_closed_body_is_left_out_and_noted_in_every_order() {
        use solidcore::topology::brep::sheet::sheet_on;
        all_fixes();
        let make_rect =
            |origin: Point3, u: solidcore::Vec3, v: solidcore::Vec3, w: f64, h: f64| -> Body {
                session::run("rect", |k| {
                    let p = Plane::new(
                        origin,
                        u,
                        v,
                        Vec2::new(1.0, 1.0),
                        &Extent2d::from_bounds(0.0, 0.0, w, h),
                    );
                    let (b, _) = sheet_on(k, Surface::from(p), 1e-6)?;
                    Ok(b)
                })
                .map(Body::new)
                .unwrap()
            };
        let vx = solidcore::Vec3::new(1.0, 0.0, 0.0);
        let vy = solidcore::Vec3::new(0.0, 1.0, 0.0);
        let vz = solidcore::Vec3::new(0.0, 0.0, 1.0);
        let left_cap = make_rect(Point3::new(0.0, 0.0, 0.0), vy, vz, 10.0, 10.0);
        let right_cap = make_rect(Point3::new(20.0, 0.0, 0.0), vy, vz, 10.0, 10.0);
        let mid = make_rect(Point3::new(10.0, 0.0, 0.0), vy, vz, 10.0, 10.0);
        let l_bot = make_rect(Point3::new(0.0, 0.0, 0.0), vx, vy, 10.0, 10.0);
        let l_top = make_rect(Point3::new(0.0, 0.0, 10.0), vx, vy, 10.0, 10.0);
        let l_front = make_rect(Point3::new(0.0, 0.0, 0.0), vx, vz, 10.0, 10.0);
        let l_back = make_rect(Point3::new(0.0, 10.0, 0.0), vx, vz, 10.0, 10.0);
        let r_bot = make_rect(Point3::new(10.0, 0.0, 0.0), vx, vy, 10.0, 10.0);
        let r_top = make_rect(Point3::new(10.0, 0.0, 10.0), vx, vy, 10.0, 10.0);
        let r_front = make_rect(Point3::new(10.0, 0.0, 0.0), vx, vz, 10.0, 10.0);
        let r_back = make_rect(Point3::new(10.0, 10.0, 0.0), vx, vz, 10.0, 10.0);

        let assert_box_left_out = |tag: &str, list: &[&Body], want_idx: usize| {
            let s = stitch_at_requested_tolerance_noted(gather(list).unwrap(), 0.01).unwrap();
            assert!(s.closed, "{tag}: expected closed solid");
            assert_eq!(s.left_out, vec![want_idx], "{tag}: wrong left_out");
            let v = s.body.volume(1e-6).unwrap();
            assert!((v - 2000.0).abs() < 1e-4, "{tag}: volume={v}");
        };

        assert_box_left_out(
            "box_mid_last",
            &[
                &left_cap, &l_bot, &l_top, &l_front, &l_back, &right_cap, &r_bot, &r_top, &r_front,
                &r_back, &mid,
            ],
            10,
        );
        assert_box_left_out(
            "box_mid_first",
            &[
                &mid, &left_cap, &l_bot, &l_top, &l_front, &l_back, &right_cap, &r_bot, &r_top,
                &r_front, &r_back,
            ],
            0,
        );
        assert_box_left_out(
            "box_mid_interleaved",
            &[
                &l_front, &mid, &r_back, &l_back, &left_cap, &l_bot, &l_top, &right_cap, &r_bot,
                &r_top, &r_front,
            ],
            1,
        );
        // Without the dividing sheet, the 10 outer sheets close into the 2000 mm^3 solid with no
        // left-out faces.
        let box_s = stitch_at_requested_tolerance_noted(
            gather(&[
                &left_cap, &l_bot, &l_top, &l_front, &l_back, &right_cap, &r_bot, &r_top, &r_front,
                &r_back,
            ])
            .unwrap(),
            0.01,
        )
        .unwrap();
        assert!(box_s.closed);
        assert!(box_s.left_out.is_empty());
        assert!((box_s.body.volume(1e-6).unwrap() - 2000.0).abs() < 1e-4);

        // Stitching a dividing sheet into an already-closed box solid leaves the sheet out and
        // notes it.
        let s = stitch_at_requested_tolerance_noted(gather(&[&box_s.body, &mid]).unwrap(), 0.01)
            .unwrap();
        assert!(s.closed);
        assert_eq!(s.left_out, vec![10]);
        assert!((s.body.volume(1e-6).unwrap() - 2000.0).abs() < 1e-4);

        // A partial flap inside the box (only y = 0..5, free edge at y = 5) does not divide the
        // body and must not be left out.
        let flap = make_rect(Point3::new(10.0, 0.0, 0.0), vy, vz, 5.0, 10.0);
        let flap_res = stitch_at_requested_tolerance_noted(
            gather(&[
                &left_cap, &l_bot, &l_top, &l_front, &l_back, &right_cap, &r_bot, &r_top, &r_front,
                &r_back, &flap,
            ])
            .unwrap(),
            0.01,
        );
        if let Ok(stitched) = flap_res {
            assert!(stitched.left_out.is_empty(), "flap must not be left out");
            assert!(!stitched.closed, "flap stays in open body");
        }

        let circle = |z: f64| -> crate::sweep::Curve {
            crate::sweep::Curve::Arc {
                center: [0.0, 0.0, z],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: 20.0,
                start: 0.0,
                end: std::f64::consts::TAU,
            }
        };
        let low = crate::sweep::extrude(
            &[circle(0.0)],
            [0.0, 0.0, 1.0],
            15.0,
            0.0,
            crate::sweep::DraftCorner::default(),
            false,
        )
        .unwrap();
        let high = crate::sweep::extrude(
            &[circle(15.0)],
            [0.0, 0.0, 1.0],
            25.0,
            0.0,
            crate::sweep::DraftCorner::default(),
            false,
        )
        .unwrap();
        let bot = crate::sweep::planar_faces(&[circle(0.0)]).unwrap();
        let mid_d = crate::sweep::planar_faces(&[circle(15.0)]).unwrap();
        let top = crate::sweep::planar_faces(&[circle(40.0)]).unwrap();
        let want_cyl = std::f64::consts::PI * 400.0 * 40.0;

        for (tag, list, want_idx) in [
            ("cyl_mid_1st", [&mid_d, &low, &high, &bot, &top], 0usize),
            ("cyl_mid_2nd", [&low, &mid_d, &high, &bot, &top], 1),
            ("cyl_mid_3rd", [&low, &high, &mid_d, &bot, &top], 2),
            ("cyl_mid_4th", [&low, &high, &bot, &mid_d, &top], 3),
            ("cyl_mid_5th", [&low, &high, &bot, &top, &mid_d], 4),
        ] {
            let s = stitch_at_requested_tolerance_noted(gather(&list).unwrap(), 0.01).unwrap();
            assert!(s.closed, "{tag}: expected closed solid");
            assert_eq!(s.left_out, vec![want_idx], "{tag}: wrong left_out");
            let v = s.body.volume(1e-6).unwrap();
            assert!(
                (v - want_cyl).abs() < 1e-2,
                "{tag}: volume={v} vs {want_cyl}"
            );
        }

        let cup1 = stitch_at_requested_tolerance(gather(&[&low, &bot]).unwrap(), 0.01)
            .unwrap()
            .0;
        let cup2 = stitch_at_requested_tolerance(gather(&[&high, &top]).unwrap(), 0.01)
            .unwrap()
            .0;
        for (tag, list, want_idx) in [
            ("cups_mid_last", [&cup1, &cup2, &mid_d], 4usize),
            ("cups_mid_first", [&mid_d, &cup1, &cup2], 0),
        ] {
            let s = stitch_at_requested_tolerance_noted(gather(&list).unwrap(), 0.01).unwrap();
            assert!(s.closed, "{tag}: expected closed solid");
            assert_eq!(s.left_out, vec![want_idx], "{tag}: wrong left_out");
            let v = s.body.volume(1e-6).unwrap();
            assert!(
                (v - want_cyl).abs() < 1e-2,
                "{tag}: volume={v} vs {want_cyl}"
            );
        }

        // Without the middle disc, the cylinder closes with no left-out faces.
        let cyl_s =
            stitch_at_requested_tolerance_noted(gather(&[&low, &high, &bot, &top]).unwrap(), 0.01)
                .unwrap();
        assert!(cyl_s.closed);
        assert!(cyl_s.left_out.is_empty());
        assert!((cyl_s.body.volume(1e-6).unwrap() - want_cyl).abs() < 1e-2);

        // Open T-junction of three sheets (no closed body): still succeeds as an open surface with
        // no left-out faces.
        let w1 = make_rect(Point3::new(-10.0, 0.0, 0.0), vx, vz, 10.0, 10.0);
        let w2 = make_rect(Point3::new(0.0, 0.0, 0.0), vx, vz, 10.0, 10.0);
        let w3 = make_rect(Point3::new(0.0, 0.0, 0.0), vy, vz, 10.0, 10.0);
        let t_open =
            stitch_at_requested_tolerance_noted(gather(&[&w1, &w2, &w3]).unwrap(), 0.01).unwrap();
        assert!(!t_open.closed);
        assert!(t_open.left_out.is_empty());
        assert_eq!(t_open.body.counts().unwrap()[0], 3);
    }
}
