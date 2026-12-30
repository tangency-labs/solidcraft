//! Sewing and merging: a body's faces sewn along the vertices and edges that coincide within a
//! tolerance, then oriented; several bodies gathered into one and sewn ([`gather`], [`sew`]);
//! the edges one face uses ([`open_edges`]); the edges lying on one two other faces share, which
//! an edge of at most two faces leaves apart ([`edges_on_shared_edges`]); and faces merged across
//! the edges between them ([`merge_faces`], [`merge_faces_with`]).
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
//! **Sheets round a seam.** Where three sheets or more end on one curve, `StitchFaces` joins the
//! first two in their stored order. [`stitch_sheets`] and [`stitch_sheets_at_requested_tolerance`] then
//! look for sheets that run on into each other there and face opposite ways, and sew again with
//! those joined first; the other callers' joining stays as it is.
//!
//! **A wall two solids share** is there twice, once for each. At its edges the stitch could glue
//! a side of the one solid to the wall of the other. The Stitch command and the copies a pattern
//! makes of it tell such solids apart first and sew each alone ([`touching_shells_sewn`]); where
//! the faces don't tell, the sewn solid is asked whether its material takes one space twice
//! ([`filled_twice`]), and refused if so ([`Error::FilledTwice`]).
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

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use solidcore::heal::stitch::parted::{
    face_pair, joined_smoothly, parted_seams, shared_edges, JoinFirst, PartedSeam, SharedEdge,
};
use solidcore::heal::stitch::walls::{box_within, boxes_apart, filled_twice, shells_apart, Shells};
use solidcore::kernel::Kernel;
use solidcore::mass::integrator::properties::region_material;
use solidcore::query::brep::{calculate_bounding_box, BoundingBoxOptions, BrepQuery};
use solidcore::topology::brep::p1 as bl;
use solidcore::topology::brep::p1::SetRegionVoidType;
use solidcore::topology::brep::p2::{
    cover_widest_tolerance, is_manifold_solid, shell_vertices, ArenaNotifyState,
};
use solidcore::topology::brep::p3::{
    brep_copy, brep_copy_mapped, delete_face, merge_brep, merge_brep_with_context, new_brep,
    notify_serial, orient_trimmed_surfaces, topology_ref, with_kernel_callbacks, CopySource,
    DeleteFaceOptions,
};
use solidcore::topology::brep::p4::{
    stitch_faces, stitch_faces_at_requested_tolerance, stitch_faces_joining_first,
};
use solidcore::topology::brep::p5::{
    find_and_set_infinite_region, remove_topological_edges_and_vertices,
    remove_topological_joins_between_curves,
};
use solidcore::topology::brep::p7::copy_faces_carrying_checked;
use solidcore::topology::brep::validation::{
    check_brep_scoped, validate_and_update_tolerances, CheckLevel, ValidityScope,
};
use solidcore::topology::edgeuse::p1::edge_is_lamina;
use solidcore::topology::edgeuse::p3::has_very_long_edges;
use solidcore::topology::face::p1::swap_uv_with_notifications;
use solidcore::topology::face::p2::{self as face_p2, face_side_regions};
use solidcore::topology::proto_topology::p1::CopyBrepMap;
use solidcore::topology::topology_traverser::{face_edges, Marks};
use solidcore::topology::vertexuse::edge_is_wire;
use solidcore::topology::{edge, Brep, EdgeId, FaceId, FaceuseId, RegionId, VertexId};
use solidcore::EntityRef;

use crate::body::{finish, finish_under, give_missing_trims, Body, Contract, Expect, Proof};
use crate::error::status;
use crate::history::{self, History, Made};
use crate::measure::{locate_points, Located};
use crate::order::{self, Order};
use crate::pick::{self, Miss};
use crate::session::{note, note_back, read_body, run_on, run_taking, with_body};
use crate::{Error, Result};

type Out<T> = std::result::Result<T, Error>;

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
    stitch_with(body, How::construction(tolerance))
}

/// Sew a body with the requested tolerance as a hard pairing distance. Solids whose faces lie on
/// each other are each sewn alone.
///
/// # Errors
/// Those of [`stitch`]; [`Error::FilledTwice`] where the faces of such solids don't say which is
/// whose and sewing them gives no solids that only touch.
pub fn stitch_at_requested_tolerance(body: Body, tolerance: f64) -> Result<(Body, bool)> {
    let how = How {
        requested: true,
        apart: true,
        ..How::construction(tolerance)
    };
    stitch_with(body, how)
}

/// [`stitch_at_requested_tolerance`], joining the sheets at a seam more than two of them share as
/// [`stitch_sheets`] does.
///
/// # Errors
/// Those of [`stitch_at_requested_tolerance`].
pub fn stitch_sheets_at_requested_tolerance(body: Body, tolerance: f64) -> Result<(Body, bool)> {
    let how = How {
        requested: true,
        sheets: true,
        apart: true,
        ..How::construction(tolerance)
    };
    stitch_with(body, how)
}

/// [`stitch`] for a copy of what [`stitch_at_requested_tolerance`] sewed (with `sheets`,
/// [`stitch_sheets_at_requested_tolerance`]), as a pattern makes: solids whose faces lie on each
/// other are each sewn alone, as they were there.
///
/// # Errors
/// Those of [`stitch_at_requested_tolerance`].
pub fn stitch_copy(body: Body, tolerance: f64, sheets: bool) -> Result<(Body, bool)> {
    let how = How {
        sheets,
        apart: true,
        ..How::construction(tolerance)
    };
    stitch_with(body, how)
}

/// [`stitch`] for sheets a user sees each side of. Where more than two sheets end on one seam the
/// sewing joins two at a time, in the order they are stored; two that run on into each other
/// there (one flat sheet cut by the seam a wall stands on) can be joined to the wall alone, and
/// then come out facing opposite ways. Such a seam is sewn again with those two joined first and
/// the wall left beside them, where every other joined edge stays joined, no faces disagree that
/// agreed, and the check passes the result. A body with no such seam comes out as [`stitch`] makes
/// it. Separate solids may be picked too: their enclosed faces keep their joins and sides, and
/// the spaces they enclose stay filled or empty as before.
///
/// # Errors
/// Those of [`stitch`].
pub fn stitch_sheets(body: Body, tolerance: f64) -> Result<(Body, bool)> {
    let how = How {
        sheets: true,
        ..How::construction(tolerance)
    };
    stitch_with(body, how)
}

/// [`stitch`] without raising the body's tolerance to cover the widest sewn item
/// ([`cover_widest_tolerance`]): the body keeps the tolerances SMLib's own stitch gives it, as
/// Repair Part needs, which sews parts whose check already fails the tolerance-bound tests.
///
/// # Errors
/// Those of [`stitch`].
pub fn stitch_uncovered(body: Body, tolerance: f64) -> Result<(Body, bool)> {
    let how = How {
        cover: false,
        ..How::construction(tolerance)
    };
    stitch_with(body, how)
}

/// [`stitch`] of the faces a file's import read. In a part that [`has_very_long_edges`], the trims
/// of the long ones are held to their edges by a sampled distance, not a proved one
/// ([`Kernel::with_long_trims_sampled`]), and the sewn body gets the trims it lacks in the same
/// way, which its record would otherwise prove one by one. Any other body is sewn as [`stitch`]
/// sews it.
///
/// # Errors
/// Those of [`stitch`].
#[allow(clippy::needless_pass_by_value)]
pub fn stitch_imported(body: Body, tolerance: f64) -> Result<(Body, bool)> {
    let how = How {
        imported: true,
        ..How::construction(tolerance)
    };
    stitch_with(body, how)
}

/// A sewing whose result is kept a surface: with `requested` that of
/// [`stitch_at_requested_tolerance`], else that of [`stitch_copy`]; with `sheets`, joined at a seam
/// as [`stitch_sheets`] does. It holds no material, so solids whose faces lie on each other may
/// overlap: sewn as one where their faces don't say which is whose, not refused.
///
/// # Errors
/// Those of [`stitch`].
pub fn stitch_as_surface(
    body: Body,
    tolerance: f64,
    requested: bool,
    sheets: bool,
) -> Result<(Body, bool)> {
    let how = How {
        requested,
        sheets,
        apart: true,
        material: false,
        ..How::construction(tolerance)
    };
    stitch_with(body, how)
}

/// How [`stitch_with`] sews.
#[derive(Clone, Copy)]
#[allow(clippy::struct_excessive_bools)] // independent switches of the sewing
struct How {
    /// The distance vertices and edges are paired within.
    tolerance: f64,
    /// Raise the body's tolerance over its widest item ([`cover_widest_tolerance`]).
    cover: bool,
    /// Explicit Sew: the gap limit rather than entity uncertainty in both passes.
    requested: bool,
    /// Sew seams again whose sheets run on into each other facing opposite ways
    /// ([`with_smooth_seams_joined`]).
    sheets: bool,
    /// The faces are a file's ([`stitch_imported`]), with very long edges among theirs.
    imported: bool,
    /// Solids whose faces lie on each other are told apart first ([`touching_shells_sewn`]).
    apart: bool,
    /// A closed result holds material, so none of it may be there twice ([`filled_twice`]).
    material: bool,
}

impl How {
    /// [`stitch`]'s own.
    const fn construction(tolerance: f64) -> Self {
        Self {
            tolerance,
            cover: true,
            requested: false,
            sheets: false,
            imported: false,
            apart: false,
            material: true,
        }
    }
}

/// What [`sewn`] made.
struct Sheets {
    /// The sewn B-rep.
    brep: Brep,
    /// Its count of lamina edges.
    lamina: u32,
    /// Shared-edge closing kept a copy, whose ids no longer name the input's faces.
    renumbered: bool,
}

/// `body` sewn as `how` says; with whether it closed into a solid.
#[allow(clippy::needless_pass_by_value)]
fn stitch_with(body: Body, how: How) -> Result<(Body, bool)> {
    if !positive(how.tolerance) {
        return Err(Error::Argument);
    }
    if body.is_poisoned() {
        return Err(Error::Internal(
            "SmBrep::StitchFaces: the body was left unfinished by an earlier panic".into(),
        ));
    }
    run_taking("SmBrep::StitchFaces", &[("body", &body)], |k| {
        if how.imported && has_very_long_edges(&body.lock())? {
            k.with_long_trims_sampled(|k| taken_sewn(k, &body, how))
        } else {
            let how = How {
                imported: false,
                ..how
            };
            taken_sewn(k, &body, how)
        }
    })?
}

/// [`stitch_with`]'s work on `body`'s B-rep, which it takes; the outer error is the kernel's, the
/// inner one the stitch's refusal.
fn taken_sewn(k: &mut Kernel, body: &Body, how: How) -> solidcore::Result<Out<(Body, bool)>> {
    let mut b = std::mem::replace(&mut *body.lock(), Brep::new());
    let shells = if how.apart {
        shells_apart(k, &mut b, how.tolerance)?
    } else {
        Shells::Alone
    };
    let touching = shells != Shells::Alone;
    if let Shells::Apart(shells) = shells {
        let tagged = history::tag_all(&mut b);
        if let Some(mut all) = touching_shells_sewn(k, &mut b, shells, how)? {
            if tagged.is_ok() {
                listed_as_sewn_whole(k, &mut all, b, how)?;
            }
            if let Err(e) = history::clear(&mut all) {
                return Ok(Err(e));
            }
            return match completed(k, all, how)? {
                Ok(brep) => {
                    let all = Sheets {
                        brep,
                        lamina: 0,
                        renumbered: true,
                    };
                    solid_or_sheets(k, all, how, touching)
                }
                Err(e) => Ok(Err(e)),
            };
        }
        if let Err(e) = history::clear(&mut b) {
            return Ok(Err(e));
        }
    }
    // the sheets as they came, to sew again: two alone share no seam with a third
    let unsewn = if how.sheets && b.face_list().len() > 2 {
        unless_stopped(brep_copy_mapped(k, &b))?
    } else {
        None
    };
    let mut sewn = match sewn(k, b, how, &[])? {
        Ok(sewn) => sewn,
        Err(e) => return Ok(Err(e)),
    };
    if let Some((unsewn, copies)) = unsewn {
        // a sewing tried and given up is no refusal of this one
        let noted = note();
        sewn = with_smooth_seams_joined(k, sewn, &unsewn, &copies, how)?;
        note_back(noted);
    }
    solid_or_sheets(k, sewn, how, touching)
}

/// The sewn body with whether it is a closed solid. With `touching`, solids in it lie on each
/// other: one whose material would take the same space twice is refused ([`filled_twice`]).
fn solid_or_sheets(
    k: &mut Kernel,
    sewn: Sheets,
    how: How,
    touching: bool,
) -> solidcore::Result<Out<(Body, bool)>> {
    let (mut b, lamina) = (sewn.brep, sewn.lamina);
    let closed = lamina == 0 && is_manifold_solid(&b)?;
    if touching && closed && how.material {
        if let Some(at) = filled_twice(k, &mut b, how.tolerance)? {
            let at = [at.x, at.y, at.z];
            return Ok(Err(Error::FilledTwice { at }));
        }
    }
    // Kept a surface, one solid in another is as faces sewn in one go make it: its space void.
    // Sewn each on its own, both came as material, which no record holds one inside the other.
    if touching && closed && !how.material && !faces_between_material(&b)?.is_empty() {
        void_in_turn(&mut b)?;
    }
    Ok(Ok((Body::new(b), closed)))
}

/// The void flags of `b` set across its faces: the space outside void, what lies across a face
/// of it material, what lies across a face of that void again. As [`void_by_nesting`] where every
/// shell lies apart; that goes from shell to shell, and one that touches the shell around it is
/// in one with it there. Left as they are where a space would be both, or a face has no space on
/// a side of it.
fn void_in_turn(b: &mut Brep) -> solidcore::Result<()> {
    let mut across: BTreeMap<RegionId, BTreeSet<RegionId>> = BTreeMap::new();
    for f in bl::faces(b, None)? {
        let [Some(r1), Some(r2)] = face_side_regions(b, f)? else {
            return Ok(());
        };
        across.entry(r1).or_default().insert(r2);
        across.entry(r2).or_default().insert(r1);
    }
    let Some(outside) = b.infinite_region() else {
        return Ok(());
    };
    let mut void = BTreeMap::from([(outside, true)]);
    let mut next = vec![outside];
    while let Some(r) = next.pop() {
        let here = void.get(&r) == Some(&true);
        for &other in across.get(&r).into_iter().flatten() {
            match void.entry(other) {
                Entry::Vacant(flag) => {
                    flag.insert(!here);
                    next.push(other);
                }
                Entry::Occupied(flag) if *flag.get() == here => return Ok(()),
                Entry::Occupied(_) => {}
            }
        }
    }
    for (r, is_void) in void {
        b.region_mut(r)?.set_is_void(i32::from(is_void));
    }
    Ok(())
}

/// `b` glued, closed onto shared edges where that closes a space, and its faces oriented; the
/// pairs `join_first` glued before any other at their seams.
fn sewn(
    k: &mut Kernel,
    mut b: Brep,
    how: How,
    join_first: &[JoinFirst],
) -> solidcore::Result<Out<Sheets>> {
    let How {
        tolerance,
        requested,
        ..
    } = how;
    let outcome = if !join_first.is_empty() {
        stitch_faces_joining_first(k, &mut b, tolerance, requested, join_first)
    } else if requested {
        stitch_faces_at_requested_tolerance(k, &mut b, tolerance, false)
    } else {
        stitch_faces(k, &mut b, tolerance, None, false)
    };
    let mut lamina = match outcome {
        Ok(o) => o.lamina_edges,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(e) => return Ok(Err(status(e))),
    };
    let mut renumbered = false;
    if lamina != 0 {
        (b, renumbered) = match close_onto_shared_edges(k, b, tolerance, &mut lamina, requested)? {
            Ok(closed) => closed,
            Err(e) => return Ok(Err(e)),
        };
    } else if let Err(e) = fill_closed_shell(k, &mut b) {
        if e.is_cancelled() {
            return Err(e);
        }
        return Ok(Err(status(e)));
    }
    let oriented = with_kernel_callbacks(k, &mut b, |k, b, env| {
        let mut marks = Marks::default();
        orient_trimmed_surfaces(k, b, env, &mut marks, true, lamina != 0, None)
    });
    if let Err(e) = oriented {
        if e.is_cancelled() {
            return Err(e);
        }
        return Ok(Err(status(e)));
    }
    Ok(completed(k, b, how)?.map(|brep| Sheets {
        brep,
        lamina,
        renumbered,
    }))
}

/// The sewn `b` with the trims a file lacks, and its tolerance raised over its widest item, as `how`
/// says.
fn completed(k: &mut Kernel, mut b: Brep, how: How) -> solidcore::Result<Out<Brep>> {
    if how.imported {
        give_missing_trims(k, &mut b)?;
    }
    if how.cover {
        if let Err(e) = cover_widest_tolerance(k, &mut b) {
            if e.is_cancelled() {
                return Err(e);
            }
            return Ok(Err(status(e)));
        }
    }
    b.refresh_cached_topology();
    Ok(Ok(b))
}

/// The solids in `b` that touch, given the faces of each shell ([`shells_apart`]): each sewn alone,
/// so no edge of one can be glued to another's, and all put in one body, no edge left free.
/// `None` where a shell sewn alone does not make a solid: `b` is then sewn as a whole.
///
/// A shell inside another solid's material is that solid's cavity, and is sewn with it, so the
/// nesting makes it void as it does in any stitch.
///
/// Points and wires of `b` that belong to no face stay in the body beside the solids, which then
/// is not a closed solid, as when `b` is sewn as a whole. So do the solids of a body that came
/// with a partition, a face with material on both sides: its shells say nothing of cavities.
fn touching_shells_sewn(
    k: &mut Kernel,
    b: &mut Brep,
    shells: Vec<Vec<FaceId>>,
    how: How,
) -> solidcore::Result<Option<Brep>> {
    let tolerance = how.tolerance;
    // a region the kernel is unsure of is for the stitch of the whole
    let Ok(partitions) = faces_between_material(b) else {
        return Ok(None);
    };
    let (kept, shells): (Vec<_>, Vec<_>) = if partitions.is_empty() {
        (Vec::new(), shells)
    } else {
        let mut sorted = (Vec::new(), Vec::new());
        for faces in shells {
            let whole = !any_free_edge(b, &faces)?;
            if whole { &mut sorted.0 } else { &mut sorted.1 }.push(faces);
        }
        sorted
    };
    let Ok(beside) = beside_the_faces(k, b, &kept)? else {
        return Ok(None);
    };
    let mut kept_boxes = Vec::new();
    for faces in &kept {
        let mut alone = faces_alone(k, b, faces)?;
        kept_boxes.push(calculate_bounding_box(
            k,
            &mut alone,
            BoundingBoxOptions::default(),
        )?);
    }
    let mut solids = Vec::new();
    for faces in shells {
        let Some(solid) = sew_solid(k, b, &faces, how)? else {
            return Ok(None);
        };
        solids.push((faces, solid));
    }
    // one in the other: which space is material is then for the stitch of the whole to say
    for (_, solid) in &mut solids {
        let own = calculate_bounding_box(k, solid, BoundingBoxOptions::default())?;
        if kept_boxes
            .iter()
            .any(|kept| box_within(&own, kept, tolerance) || box_within(kept, &own, tolerance))
        {
            return Ok(None);
        }
    }
    let Some(Nesting { cavities, depths }) = cavities_of(k, &mut solids, tolerance)? else {
        return Ok(None);
    };
    let mut pieces = Vec::new();
    for (at, ((mut faces, solid), depth)) in solids.into_iter().zip(depths).enumerate() {
        let Some(own) = cavities.get(&at) else {
            pieces.push((depth, solid));
            continue;
        };
        if own.is_empty() {
            continue; // a cavity, sewn with the solid round it
        }
        faces.extend(own);
        let Some(solid) = sew_solid(k, b, &faces, how)? else {
            return Ok(None);
        };
        pieces.push((depth, solid));
    }
    // a solid in another's cavity after the one that has it
    pieces.sort_by_key(|&(depth, _)| depth);
    let mut pieces = pieces.into_iter();
    let Some((_, mut all)) = pieces.next() else {
        return Ok(None);
    };
    for (depth, mut piece) in pieces {
        let outside = if depth == 0 {
            None
        } else {
            all.refresh_cached_topology();
            let at = points_on_faces(k, &mut piece)?;
            match one_place(k, &all, &at) {
                Some((region, false)) if Some(region) != all.infinite_region() => Some(region),
                _ => return Ok(None),
            }
        };
        put_in(k, &mut all, piece, outside)?;
    }
    if let Some(beside) = beside {
        put_in(k, &mut all, beside, None)?;
    }
    Ok(Some(all))
}

/// The faces, edges and vertices of `all`, solids that touch and were each sewn alone
/// ([`touching_shells_sewn`]), listed in the order that sewing `b`, the body they came from, as a
/// whole gives them; whether they are. Of two walls that lie on each other a pick by a point means
/// the first listed, so a design saved before the solids were told apart keeps the one it had.
///
/// The whole sewing gives the order and nothing else: shape and refusals are `all`'s. An entity is
/// known in both by its tag ([`history::tag_all`]), an edge or vertex sewn from several by the first
/// of them. `all` keeps its own order, of everything, where the whole is not sewn or one entity is
/// not found in it.
fn listed_as_sewn_whole(
    k: &mut Kernel,
    all: &mut Brep,
    b: Brep,
    how: How,
) -> solidcore::Result<bool> {
    let how = How {
        cover: false,
        imported: false,
        ..how
    };
    // a sewing tried for its order alone is no refusal of this one
    let noted = note();
    let whole = unless_stopped(sewn(k, b, how, &[]));
    note_back(noted);
    let Some(Ok(Sheets { brep: whole, .. })) = whole? else {
        return Ok(false);
    };
    let faces = listed_as(
        all,
        all.face_list(),
        &whole,
        whole.face_list(),
        EntityRef::Face,
    );
    let edges = listed_as(
        all,
        all.edge_list(),
        &whole,
        whole.edge_list(),
        EntityRef::Edge,
    );
    let vertices = listed_as(
        all,
        all.vertex_list(),
        &whole,
        whole.vertex_list(),
        EntityRef::Vertex,
    );
    let (Some(faces), Some(edges), Some(vertices)) = (faces, edges, vertices) else {
        return Ok(false);
    };
    // a face is never sewn from two, so each has one of its own there
    let one_each = faces.len() == whole.face_list().len()
        && faces
            .iter()
            .enumerate()
            .all(|(at, &(place, _))| at == place);
    if !one_each {
        return Ok(false);
    }
    all.set_face_list(faces.into_iter().map(|(_, f)| f).collect())?;
    all.set_edge_list(edges.into_iter().map(|(_, e)| e).collect())?;
    all.set_vertex_list(vertices.into_iter().map(|(_, v)| v).collect())?;
    Ok(true)
}

/// `ids`, entities of `all`, by the place in `theirs`, those of `whole`, of the first that carries
/// one of its tags; `None` where one has no such place.
fn listed_as<T: Copy>(
    all: &Brep,
    ids: &[T],
    whole: &Brep,
    theirs: &[T],
    entity: fn(T) -> EntityRef,
) -> Option<Vec<(usize, T)>> {
    let mut places: BTreeMap<usize, usize> = BTreeMap::new();
    for (place, &id) in theirs.iter().enumerate() {
        for tag in history::tags(whole, entity(id)) {
            places.entry(tag).or_insert(place);
        }
    }
    let place = |id: T| {
        let tags = history::tags(all, entity(id));
        tags.iter().filter_map(|tag| places.get(tag)).min().copied()
    };
    let mut listed = ids
        .iter()
        .map(|&id| Some((place(id)?, id)))
        .collect::<Option<Vec<_>>>()?;
    listed.sort_by_key(|&(place, _)| place);
    Some(listed)
}

/// `piece` put in `all`, unsewn, its outer space being the region `outside` of `all` (`None`: the
/// infinite one).
fn put_in(
    k: &mut Kernel,
    all: &mut Brep,
    mut piece: Brep,
    outside: Option<RegionId>,
) -> solidcore::Result<()> {
    let serial = notify_serial(&mut k.context, &mut piece)?;
    let source_key = move |e| topology_ref(serial, e);
    with_kernel_callbacks(k, all, |k, all, env| {
        let source = CopySource {
            key_of: &source_key,
            context: None,
        };
        merge_brep_with_context(k, env, all, &piece, source, None, None, true, outside)
    })
}

/// Whether one of `faces` of `b` has an edge that only it uses.
fn any_free_edge(b: &Brep, faces: &[FaceId]) -> solidcore::Result<bool> {
    for &f in faces {
        for e in face_edges(b, f)? {
            if edge_is_lamina(b, e)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// A copy of `b` with no faces but those of `kept`: its points and wires that belong to no face
/// stay. `None` where nothing would be left, which costs one look at each edge and vertex.
fn beside_the_faces(
    k: &mut Kernel,
    b: &Brep,
    kept: &[Vec<FaceId>],
) -> solidcore::Result<Out<Option<Brep>>> {
    let mut wire = false;
    for e in bl::edges(b, None)? {
        wire = wire || edge_is_wire(b, e)?;
    }
    if kept.is_empty() && !wire && shell_vertices(b, None)?.is_empty() {
        return Ok(Ok(None));
    }
    let (mut beside, copies) = brep_copy_mapped(k, b)?;
    let mut stay = BTreeSet::new();
    for &f in kept.iter().flatten() {
        stay.insert(copies.get_at(Some(EntityRef::Face(f)))?);
    }
    let mut faces = bl::faces(&beside, None)?;
    faces.retain(|&f| !stay.contains(&Some(EntityRef::Face(f))));
    match remove_faces(k, &mut beside, faces) {
        Ok(()) => Ok(Ok(Some(beside))),
        Err(e) if e.is_cancelled() => Err(e),
        Err(e) => Ok(Err(status(e))),
    }
}

/// A body of copies of `b`'s `faces` alone, joined where they are joined in `b`.
fn faces_alone(k: &mut Kernel, b: &mut Brep, faces: &[FaceId]) -> solidcore::Result<Brep> {
    let mut alone = new_brep(k, -1.0, -1.0)?;
    alone.set_tolerance(b.tolerance());
    copy_faces_carrying_checked(k, b, faces, &mut alone, |_, e| e)?;
    alone.refresh_cached_topology();
    Ok(alone)
}

/// `b`'s `faces` sewn alone into a closed solid, `None` where they don't make one.
fn sew_solid(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    how: How,
) -> solidcore::Result<Option<Brep>> {
    let alone = faces_alone(k, b, faces)?;
    // its tolerance and the trims a file lacks are for the whole body, in the end
    let how = How {
        cover: false,
        imported: false,
        ..how
    };
    let solid = match sewn(k, alone, how, &[])? {
        Ok(made) if made.lamina == 0 => made.brep,
        _ => return Ok(None),
    };
    let whole = bl::faces(&solid, None)?.len() == faces.len() && is_manifold_solid(&solid)?;
    Ok(whole.then_some(solid))
}

/// Where one of the closed shells of `body` cuts into the solid of another: a point of its faces in
/// the other's material, some of its faces being out of it. `None` where none does as far as a
/// point on each face shows, and for one inside another. For the words of a refusal: the check
/// that refused the body says only that its shells don't lie in each other.
///
/// # Errors
/// The kernel's.
pub fn solids_that_cross(body: &Body) -> Result<Option<[f64; 3]>> {
    read_body("stitch::solids_that_cross", body, |k, b| {
        let mut b = brep_copy(k, b)?;
        let tolerance = b.tolerance();
        let how = How {
            requested: true,
            ..How::construction(tolerance)
        };
        let mut left: BTreeSet<FaceId> = bl::faces(&b, None)?.into_iter().collect();
        let mut solids = Vec::new();
        while let Some(first) = left.pop_first() {
            let mut shell = vec![first];
            let mut at = 0;
            while let Some(&f) = shell.get(at) {
                for e in face_edges(&b, f)? {
                    let next = edge::faces(&b, e, None)?.into_iter();
                    shell.extend(next.filter(|other| left.remove(other)));
                }
                at += 1;
            }
            let Some(mut solid) = sew_solid(k, &mut b, &shell, how)? else {
                return Ok(None);
            };
            let around = calculate_bounding_box(k, &mut solid, BoundingBoxOptions::default())?;
            let on = points_on_faces(k, &mut solid)?;
            solids.push((solid, around, on));
        }
        for (i, (solid, around, _)) in solids.iter().enumerate() {
            for (j, (_, other, on)) in solids.iter().enumerate() {
                if i == j || boxes_apart(around, other, tolerance) {
                    continue;
                }
                let (mut within, mut out) = (None, false);
                for (located, &p) in locate_points(k, solid, on).into_iter().zip(on) {
                    match located {
                        Ok(Located::InRegion {
                            material: Some(true),
                            ..
                        }) => {
                            within = Some(p);
                        }
                        Ok(Located::InRegion { .. }) => out = true,
                        _ => {}
                    }
                }
                if within.is_some() && out {
                    return Ok(within);
                }
            }
        }
        Ok(None)
    })
}

/// A point inside each face of `b`.
fn points_on_faces(k: &mut Kernel, b: &mut Brep) -> solidcore::Result<Vec<[f64; 3]>> {
    let mut points = Vec::new();
    for f in bl::faces(b, None)? {
        let samples = face_p2::interior_line_samples(k, b, f, 0.45)?;
        points.extend(samples.into_iter().next().map(|p| [p.x, p.y, p.z]));
    }
    Ok(points)
}

/// The one region of `b` that `points` lie in, and whether it is material, those on `b`'s own
/// faces left out. `None` where all are, where two lie in different regions (the shell they are
/// of crosses `b`), and where one's place is unsure.
fn one_place(k: &Kernel, b: &Brep, points: &[[f64; 3]]) -> Option<(RegionId, bool)> {
    let mut place = None;
    for located in locate_points(k, b, points) {
        let Ok(located) = located else {
            return None;
        };
        if let Located::InRegion { region, material } = located {
            let here = (region, material?);
            if *place.get_or_insert(here) != here {
                return None;
            }
        }
    }
    place
}

/// How several closed shells lie in each other, by their indices.
struct Nesting {
    /// The faces of a solid's cavities by the solid's index, and an empty list for each cavity.
    cavities: BTreeMap<usize, Vec<FaceId>>,
    /// In how many of the others each shell lies.
    depths: Vec<usize>,
}

/// Which of `solids`, each a closed shell sewn alone with the faces it was sewn from, are
/// cavities, by how many of the others hold them: inside an odd number, a shell bounds a void of
/// the innermost of them. `None` where a shell's place in another can't be told, as with every
/// one of its faces on the other.
fn cavities_of(
    k: &mut Kernel,
    solids: &mut [(Vec<FaceId>, Brep)],
    tolerance: f64,
) -> solidcore::Result<Option<Nesting>> {
    let mut boxes = Vec::new();
    let mut points = Vec::new();
    for (_, solid) in solids.iter_mut() {
        boxes.push(calculate_bounding_box(
            k,
            &mut *solid,
            BoundingBoxOptions::default(),
        )?);
        points.push(Vec::<[f64; 3]>::new());
    }
    let mut holders: Vec<Vec<usize>> = vec![Vec::new(); solids.len()];
    for (inner, held) in holders.iter_mut().enumerate() {
        for outer in 0..solids.len() {
            let (Some(small), Some(large)) = (boxes.get(inner), boxes.get(outer)) else {
                continue;
            };
            if inner == outer || !box_within(small, large, tolerance) {
                continue;
            }
            let Some(inside) = points.get_mut(inner) else {
                continue;
            };
            if inside.is_empty() {
                if let Some((_, solid)) = solids.get_mut(inner) {
                    *inside = points_on_faces(k, solid)?;
                }
            }
            let Some((_, solid)) = solids.get(outer) else {
                continue;
            };
            match one_place(k, solid, inside) {
                Some((_, true)) => held.push(outer),
                Some((_, false)) => {}
                None => return Ok(None),
            }
        }
    }
    let mut cavities: BTreeMap<usize, Vec<FaceId>> = BTreeMap::new();
    for (at, held) in holders.iter().enumerate() {
        if held.len() % 2 == 0 {
            continue;
        }
        let round = held
            .iter()
            .max_by_key(|&&h| holders.get(h).map_or(0, Vec::len));
        if let (Some(&round), Some((faces, _))) = (round, solids.get(at)) {
            cavities.entry(round).or_default().extend(faces);
            cavities.entry(at).or_default();
        }
    }
    let depths = holders.iter().map(Vec::len).collect();
    Ok(Some(Nesting { cavities, depths }))
}

/// Most times [`with_smooth_seams_joined`] sews one body again.
const MAX_SEWN_AGAIN: usize = 32;

/// Most parted seams [`with_smooth_seams_joined`] joins one by one, which changes the fewest; a
/// body with more has them all joined at once first.
const JOINED_ONE_BY_ONE: usize = 8;

/// What [`with_smooth_seams_joined`] compares two sewings of the same sheets by, each face named
/// by its id in the unsewn body.
struct Seams {
    /// The sheets that run on into each other facing opposite ways.
    parted: Vec<PartedSeam>,
    /// The edges two faces share.
    shared: Vec<SharedEdge>,
    /// Enclosed spaces, named by boundary faces rather than transient region ids.
    enclosures: Enclosures,
}

/// A region's enclosing faces and whether it is filled. Sorted before comparing sewings.
#[derive(Default, PartialEq, Eq, PartialOrd, Ord)]
struct Space {
    faces: Vec<FaceId>,
    filled: bool,
}

/// Boundary faces and their grouping into filled or empty spaces, including the outside.
#[derive(Default, PartialEq, Eq)]
struct Enclosures {
    faces: BTreeSet<FaceId>,
    spaces: Vec<Space>,
}

/// The result `r`, `None` for a failure the caller does without; the kernel's stop is passed on.
fn unless_stopped<T>(r: solidcore::Result<T>) -> solidcore::Result<Option<T>> {
    match r {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// `today`, the sheets `unsewn` sewn in their stored order (`copies`: each entity of the body
/// `today` was sewn from to its copy in `unsewn`), or, where it leaves sheets that run on into
/// each other facing opposite ways ([`parted_seams`]), the same sheets with whole separate ones
/// turned over ([`turned_one_way`]), which costs no edge, or sewn again with those joined first.
/// Turning a face over cannot mend two that are connected: it would then disagree across the edge
/// it does share (tangency-labs/solidcraft#38412).
///
/// Joining two sheets can turn a third, so it goes step by step, at most [`MAX_SEWN_AGAIN`]
/// sewings in all. Each step joins one more parted seam of the last sewing, the first that comes
/// out right ([`right`]), and the steps end where none does or none is parted. The result is
/// the one with the fewest parted seams, the sheets turned over before any sewn again and the
/// earliest of those, that the check of a stitched body passes; `today` itself, untouched, unless
/// one has fewer than it.
///
/// Only sheets are joined anew. Faces round an enclosed space keep their joins and sides, as
/// do sheets connected to them. A sewing that opens, closes, fills or empties a space is not
/// taken. A body that closed wholly, or onto edges two faces already shared, is `today`.
///
/// # Errors
/// The kernel's cancelled status; a copy without a face it copied.
fn with_smooth_seams_joined(
    k: &mut Kernel,
    today: Sheets,
    unsewn: &Brep,
    copies: &CopyBrepMap<EntityRef>,
    how: How,
) -> solidcore::Result<Sheets> {
    // A shared-edge closing's copy has ids of its own: do not look them up in `copies`.
    if today.renumbered {
        return Ok(today);
    }
    let names: BTreeMap<FaceId, FaceId> = bl::faces(&today.brep, None)?
        .into_iter()
        .filter_map(|f| copy_of(copies, f).map(|named| (f, named)))
        .collect();
    let Some(Some(mut last)) = unless_stopped(seams_of(k, &today, &names, how, false))? else {
        return Ok(today);
    };
    let mut best: Option<Sheets> = None;
    let mut fewest = last.parted.len();
    if fewest > 0 {
        let turned = unless_stopped(turned_one_way(k, &today, unsewn, &last, &names, how))?;
        if let Some((made, parted)) = turned.flatten() {
            if parted == 0 {
                return Ok(made);
            }
            fewest = parted;
            best = Some(made);
        }
    }
    let mut join_first: Vec<JoinFirst> = Vec::new();
    let mut left = MAX_SEWN_AGAIN;
    'steps: while !last.parted.is_empty() {
        let mut tries: Vec<Vec<PartedSeam>> = Vec::new();
        if last.parted.len() > JOINED_ONE_BY_ONE {
            tries.push(last.parted.clone());
        }
        tries.extend(last.parted.iter().map(|seam| vec![seam.clone()]));
        for seams in tries {
            if left == 0 {
                break 'steps;
            }
            left -= 1;
            let mut asked = join_first.clone();
            asked.extend(seams.iter().map(|seam| seam.join));
            let again = unless_stopped(sewn_again(k, unsewn, how, &asked))?.flatten();
            let Some((made, now)) = again else {
                continue;
            };
            if !right(&last, &now, &seams) {
                continue;
            }
            if now.parted.len() < fewest {
                if unless_stopped(passes_check(k, &made.brep))? != Some(true) {
                    continue;
                }
                fewest = now.parted.len();
                best = Some(made);
            }
            join_first = asked;
            last = now;
            continue 'steps;
        }
        break;
    }
    Ok(best.unwrap_or(today))
}

/// `today` with whole sheets turned over so that fewer run on into each other facing opposite ways,
/// and the count of parted seams it has left; `None` where that takes turning over part of a
/// sheet, or helps nothing. A sheet here is every face reached from one across edges, whatever else
/// shares them: two of them share none, so turning one over costs no edge and no two faces come to
/// disagree across one. Of the sheets that run on into each other, the one with the first face in
/// the order of `unsewn` (the first body picked: [`gather`]) keeps its side, unless one is connected
/// to faces round an enclosed space: those faces and their whole sheet keep their side.
///
/// A sheet turned over can come to face away from a third it faced the same way as, which is then
/// turned too: each round adds what the last one's parted seams say of two sheets, and the rounds
/// end where they say nothing new, at most [`MAX_SEWN_AGAIN`] of them.
///
/// `last` is `today`'s [`Seams`], its faces named through `names`. The result has the same shared
/// edges, agreeing as they did, and passes the check of a stitched body.
fn turned_one_way(
    k: &mut Kernel,
    today: &Sheets,
    unsewn: &Brep,
    last: &Seams,
    names: &BTreeMap<FaceId, FaceId>,
    how: How,
) -> solidcore::Result<Option<(Sheets, usize)>> {
    let place: BTreeMap<FaceId, usize> = bl::faces(unsewn, None)?
        .into_iter()
        .enumerate()
        .map(|(i, f)| (f, i))
        .collect();
    let sheets = separate_sheets(&today.brep, names, &place)?;
    let fixed: BTreeSet<usize> = last
        .enclosures
        .faces
        .iter()
        .filter_map(|f| sheets.get(f).copied())
        .collect();
    let sorted = |edges: &[SharedEdge]| {
        let mut edges: Vec<_> = edges.iter().map(|e| (e.faces, e.agrees)).collect();
        edges.sort_unstable();
        edges
    };
    let mut over: BTreeMap<usize, bool> = BTreeMap::new();
    let mut apart: BTreeMap<[usize; 2], bool> = BTreeMap::new();
    let mut parted = last.parted.clone();
    let mut best: Option<(Sheets, usize)> = None;
    for _ in 0..MAX_SEWN_AGAIN {
        let known = apart.len();
        for seam in &parted {
            let [x, y] = seam.join.faces.map(|f| sheets.get(&f).copied());
            let (Some(x), Some(y)) = (x, y) else {
                return Ok(None);
            };
            if x != y {
                let turned = |sheet| over.get(&sheet).copied().unwrap_or(false);
                let differ = turned(x) == turned(y);
                apart.entry([x.min(y), x.max(y)]).or_insert(differ);
            }
        }
        if apart.len() == known {
            break;
        }
        over = sides(&apart, &fixed);
        // A whole connected sheet is fixed when any of its faces bounds a space.
        if fixed.iter().any(|sheet| over.get(sheet) == Some(&true)) {
            break;
        }
        let turned = |name: &FaceId| sheets.get(name).and_then(|s| over.get(s)) == Some(&true);
        let Some((made, now)) = with_faces_turned(k, today, names, how, turned)? else {
            break;
        };
        if now.enclosures != last.enclosures || sorted(&now.shared) != sorted(&last.shared) {
            break;
        }
        let fewest = best.as_ref().map_or(last.parted.len(), |(_, left)| *left);
        if now.parted.len() < fewest && passes_check(k, &made.brep)? {
            best = Some((made, now.parted.len()));
        }
        parted = now.parted;
    }
    Ok(best)
}

/// Whether each sheet of `apart` is turned over: `apart` says of two whether one of them is to be
/// and the other not. The first of those it ties together keeps its side; of three that cannot
/// all be as it says, the nearer to the first goes before. A sheet in `fixed` keeps its side
/// before any other: its enclosed space decides the side, not the pick order.
fn sides(apart: &BTreeMap<[usize; 2], bool>, fixed: &BTreeSet<usize>) -> BTreeMap<usize, bool> {
    let mut beside: BTreeMap<usize, Vec<(usize, bool)>> = BTreeMap::new();
    for (&[x, y], &differ) in apart {
        beside.entry(x).or_default().push((y, differ));
        beside.entry(y).or_default().push((x, differ));
    }
    let mut over: BTreeMap<usize, bool> = BTreeMap::new();
    for &first in fixed.iter().chain(beside.keys()) {
        if over.contains_key(&first) {
            continue;
        }
        over.insert(first, false);
        let mut reached = vec![(first, false)];
        let mut next = 0;
        while let Some(&(sheet, side)) = reached.get(next) {
            next += 1;
            for &(other, differ) in beside.get(&sheet).into_iter().flatten() {
                if let Entry::Vacant(slot) = over.entry(other) {
                    slot.insert(side != differ);
                    reached.push((other, side != differ));
                }
            }
        }
    }
    over
}

/// A copy of `today` with the faces whose names `turned` picks turned over, and its [`Seams`].
fn with_faces_turned(
    k: &mut Kernel,
    today: &Sheets,
    names: &BTreeMap<FaceId, FaceId>,
    how: How,
    turned: impl Fn(&FaceId) -> bool,
) -> solidcore::Result<Option<(Sheets, Seams)>> {
    k.check_cancelled("stitch::with_faces_turned")?;
    let (mut b, copies) = brep_copy_mapped(k, &today.brep)?;
    let mut copy_names = BTreeMap::new();
    let mut turn = Vec::new();
    for (&f, &name) in names {
        let Some(copy) = copy_of(&copies, f) else {
            return Ok(None);
        };
        copy_names.insert(copy, name);
        if turned(&name) {
            turn.push(copy);
        }
    }
    with_kernel_callbacks(k, &mut b, |k, b, env| {
        for f in turn {
            swap_uv_with_notifications(k, b, f, env)?;
        }
        Ok(())
    })?;
    b.refresh_cached_topology();
    let made = Sheets {
        brep: b,
        lamina: today.lamina,
        renumbered: false,
    };
    let now = seams_of(k, &made, &copy_names, how, true)?;
    Ok(now.map(|now| (made, now)))
}

/// The separate sheet each face of `b` is of, by the face's name: the smallest `place` of the faces
/// reached from it across edges.
fn separate_sheets(
    b: &Brep,
    names: &BTreeMap<FaceId, FaceId>,
    place: &BTreeMap<FaceId, usize>,
) -> solidcore::Result<BTreeMap<FaceId, usize>> {
    let mut beside: BTreeMap<FaceId, BTreeSet<FaceId>> = BTreeMap::new();
    for e in bl::edges(b, None)? {
        let faces = edge::faces(b, e, None)?;
        let Some((&first, others)) = faces.split_first() else {
            continue;
        };
        for &other in others {
            beside.entry(first).or_default().insert(other);
            beside.entry(other).or_default().insert(first);
        }
    }
    let mut sheet_of: BTreeMap<FaceId, usize> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for &start in names.keys() {
        if !seen.insert(start) {
            continue;
        }
        let mut sheet = vec![start];
        let mut next = 0;
        while let Some(f) = sheet.get(next) {
            next += 1;
            let more = beside.get(f).into_iter().flatten().copied();
            let more: Vec<FaceId> = more.filter(|f| seen.insert(*f)).collect();
            sheet.extend(more);
        }
        let named: Vec<FaceId> = sheet.iter().filter_map(|f| names.get(f).copied()).collect();
        let first = named.iter().filter_map(|f| place.get(f).copied()).min();
        if let Some(first) = first {
            sheet_of.extend(named.into_iter().map(|f| (f, first)));
        }
    }
    Ok(sheet_of)
}

/// The copy of face `f` by the map of a [`brep_copy_mapped`].
fn copy_of(copies: &CopyBrepMap<EntityRef>, f: FaceId) -> Option<FaceId> {
    match copies.get_at(Some(EntityRef::Face(f))) {
        Ok(Some(EntityRef::Face(copy))) => Some(copy),
        _ => None,
    }
}

/// The enclosed spaces of `b`, with faces named through `names`. Region ids belong to one
/// sewing only; compare a region by all its boundary faces and its material flag instead.
fn enclosures_of(
    b: &Brep,
    names: &BTreeMap<FaceId, FaceId>,
) -> solidcore::Result<Option<Enclosures>> {
    let regions = bl::regions(b, None)?;
    if regions.len() <= 1 {
        return Ok(Some(Enclosures::default()));
    }
    let mut spaces = BTreeMap::new();
    for r in regions {
        spaces.insert(
            Some(r),
            Space {
                faces: Vec::new(),
                filled: material(b, Some(r))?,
            },
        );
    }
    let mut enclosing = BTreeSet::new();
    for f in bl::faces(b, None)? {
        let [x, y] = face_side_regions(b, f)?;
        if x == y {
            continue;
        }
        let Some(&name) = names.get(&f) else {
            return Ok(None);
        };
        enclosing.insert(name);
        for r in [x, y] {
            spaces.entry(r).or_default().faces.push(name);
        }
    }
    let mut spaces: Vec<Space> = spaces.into_values().collect();
    for space in &mut spaces {
        space.faces.sort_unstable();
    }
    spaces.sort_unstable();
    Ok(Some(Enclosures {
        faces: enclosing,
        spaces,
    }))
}

/// [`Seams`] of `sheets`, its faces named through `names`; `None` for a closed or renumbered
/// body, a face with no name, or no parted seam when no comparison was requested.
fn seams_of(
    k: &mut Kernel,
    sheets: &Sheets,
    names: &BTreeMap<FaceId, FaceId>,
    how: How,
    compare: bool,
) -> solidcore::Result<Option<Seams>> {
    if sheets.lamina == 0 || sheets.renumbered {
        return Ok(None);
    }
    let b = &sheets.brep;
    let parted = parted_seams(k, b, how.tolerance)?;
    // Nothing to repair: do not read the solid's regions or shared edges, or check it.
    if parted.is_empty() && !compare {
        return Ok(None);
    }
    let Some(enclosures) = enclosures_of(b, names)? else {
        return Ok(None);
    };
    let named = |[x, y]: [FaceId; 2]| Some(face_pair(*names.get(&x)?, *names.get(&y)?));
    let parted = parted
        .into_iter()
        .filter(|seam| {
            seam.join
                .faces
                .iter()
                .chain(seam.given_up.iter().flatten())
                .all(|f| {
                    names
                        .get(f)
                        .is_some_and(|name| !enclosures.faces.contains(name))
                })
        })
        .map(|seam| {
            Some(PartedSeam {
                join: JoinFirst {
                    faces: named(seam.join.faces)?,
                    ..seam.join
                },
                given_up: seam
                    .given_up
                    .into_iter()
                    .map(named)
                    .collect::<Option<_>>()?,
            })
        })
        .collect::<Option<Vec<_>>>();
    // most bodies end here: only a parted seam needs the shared edges
    let Some(parted) = parted else {
        return Ok(None);
    };
    if parted.is_empty() && !compare {
        return Ok(None);
    }
    let shared = shared_edges(b)?
        .into_iter()
        .map(|edge| {
            Some(SharedEdge {
                faces: named(edge.faces)?,
                ..edge
            })
        })
        .collect::<Option<Vec<_>>>();
    Ok(shared.map(|shared| Seams {
        parted,
        shared,
        enclosures,
    }))
}

/// A copy of `unsewn` sewn with the pairs `asked` (its own faces) joined first, and its
/// [`Seams`]; `None` where the sewing is refused, closes wholly or onto shared edges, or does not
/// join every pair asked for facing one way in one tangent plane all along the seam
/// ([`joined_smoothly`]).
fn sewn_again(
    k: &mut Kernel,
    unsewn: &Brep,
    how: How,
    asked: &[JoinFirst],
) -> solidcore::Result<Option<(Sheets, Seams)>> {
    k.check_cancelled("stitch::sewn_again")?;
    let (copy, copies) = brep_copy_mapped(k, unsewn)?;
    let mut names = BTreeMap::new();
    for f in bl::faces(unsewn, None)? {
        if let Some(copy) = copy_of(&copies, f) {
            names.insert(copy, f);
        }
    }
    let copied = asked.iter().map(|join| {
        let [x, y] = join.faces;
        Some(JoinFirst {
            faces: face_pair(copy_of(&copies, x)?, copy_of(&copies, y)?),
            ..*join
        })
    });
    let Some(join_first) = copied.collect::<Option<Vec<_>>>() else {
        return Ok(None);
    };
    let Ok(made) = sewn(k, copy, how, &join_first)? else {
        return Ok(None);
    };
    let Some(seams) = seams_of(k, &made, &names, how, true)? else {
        return Ok(None);
    };
    for join in &join_first {
        if !joined_smoothly(k, &made.brep, join, how.tolerance)? {
            return Ok(None);
        }
    }
    Ok(Some((made, seams)))
}

/// Whether `now`, sewn with the parted `seams` of `last` joined first, costs no other edge:
/// every edge two faces shared and agreed across they still do, but for the ones given up at those
/// seams; no more edges are left open; and no two faces disagree across an edge that did not
/// before; and the same enclosed spaces are filled or empty as before.
fn right(last: &Seams, now: &Seams, seams: &[PartedSeam]) -> bool {
    let agreeing = |edges: &[SharedEdge]| {
        let mut count: BTreeMap<[FaceId; 2], usize> = BTreeMap::new();
        for edge in edges.iter().filter(|edge| edge.agrees) {
            *count.entry(edge.faces).or_default() += 1;
        }
        count
    };
    let (mut kept, have) = (agreeing(&last.shared), agreeing(&now.shared));
    // an edge given up once, though two parted pairs at one seam both name it
    let mut given_up = Vec::new();
    for seam in seams {
        for pair in &seam.given_up {
            let edge = (seam.join.at, *pair);
            if given_up.contains(&edge) {
                continue;
            }
            given_up.push(edge);
            if let Some(count) = kept.get_mut(pair) {
                *count = count.saturating_sub(1);
            }
        }
    }
    now.enclosures == last.enclosures
        && now.shared.len() >= last.shared.len()
        && kept
            .iter()
            .all(|(pair, count)| have.get(pair).copied().unwrap_or(0) >= *count)
        && now
            .shared
            .iter()
            .all(|edge| edge.agrees || last.shared.contains(edge))
}

/// Whether the kernel's check, held as a stitch's result is, passes `b`.
fn passes_check(k: &mut Kernel, b: &Brep) -> solidcore::Result<bool> {
    let mut copy = brep_copy(k, b)?;
    let check = check_brep_scoped(k, &mut copy, CheckLevel::Level2, ValidityScope::Stitched)?;
    Ok(check.is_valid())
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

pub use solidcore::query::shared_edges::EdgeOnShared;

/// The edges of `body` (`order` its record's) that lie whole along an edge two other faces share:
/// where a third face, or a further pair, meets two that are already sewn. An edge joins at most
/// two faces there, so a stitch leaves each such edge beside the shared one, open or joining a
/// pair of its own. In record edge indices and record order; the body is only read. The kernel
/// says which ([`solidcore::query::shared_edges::edges_on_shared_edges`], by proof and never by a
/// sample), `reach` being the distance the stitch pairs edges at.
///
/// # Errors
/// [`Error::Argument`] for a `reach` that is not finite and at least 0; the kernel's error.
pub fn edges_on_shared_edges(body: &Body, order: &Order, reach: f64) -> Result<Vec<EdgeOnShared>> {
    if !(reach.is_finite() && reach >= 0.0) {
        return Err(Error::Argument);
    }
    read_body("stitch::edges_on_shared_edges", body, |k, b| {
        solidcore::query::shared_edges::edges_on_shared_edges(k, b, &order.edges, reach).map(Ok)
    })?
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
    void_by_nesting(k, b)
}

/// The void flags of `b` set by nesting: the space outside void, the one in each shell there
/// material, that in a shell inside it void again.
fn void_by_nesting(k: &mut Kernel, b: &mut Brep) -> solidcore::Result<()> {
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
fn remove_faces(k: &mut Kernel, b: &mut Brep, inside: Vec<FaceId>) -> solidcore::Result<()> {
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
    deleted
}

/// `b`, stitched as a manifold with `lamina` edges left free, those glued at `tolerance` to the
/// edges they lie on whatever uses those (`StitchFaces` with `bAllowSpineEdges`), on a copy,
/// judged side by side: each face use's side material or not, before the gluing and after
/// ([`material_change`]):
/// - nothing glued: `b` as it is;
/// - a side that was material is not after (the gluing opens a material region to the
///   outside: a sheet with no sector between the faces at its rim), whatever else it closed:
///   refused, [`Error::Unsupported`];
/// - no side that was not material is after (the sheet bounds nothing with the solid's
///   faces): `b` as the manifold stitch left it, its sheet's edges lamina, so the stitch reports
///   it not closed. Gluing onto shared edges is for closing a space; this is the contract, not a
///   fallback: nothing of the gluing is kept that the result does not say;
/// - otherwise the faces the gluing put between two material regions (those that were not
///   between two before it: a partition the body came with stays) are removed; an edge with
///   more than two faces that the body did not have before (one it came with, where a
///   partition meets the boundary, stays) is refused, [`Error::Unsupported`]; else the copy
///   is the result, with its count of lamina edges.
///
/// The second value says whether that copy was kept, with entity ids of its own.
fn close_onto_shared_edges(
    k: &mut Kernel,
    b: Brep,
    tolerance: f64,
    lamina: &mut u32,
    requested: bool,
) -> solidcore::Result<Out<(Brep, bool)>> {
    let mut c = brep_copy(k, &b)?;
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
        Err(e) if e.is_cancelled() => return Err(e),
        Err(e) => return Ok(Err(status(e))),
    };
    if outcome.stitched_edges == 0 {
        return Ok(Ok((b, false)));
    }
    let (opened, closed) = material_change(&sides, &c)?;
    if opened {
        return Ok(Err(Error::Unsupported(
            "gluing a sheet onto shared edges would open the solid",
        )));
    }
    if !closed {
        return Ok(Ok((b, false)));
    }
    let inside = faces_between_material(&c)?
        .into_iter()
        .filter(|f| !partitions.contains(f))
        .collect();
    if let Err(e) = remove_faces(k, &mut c, inside) {
        if e.is_cancelled() {
            return Err(e);
        }
        return Ok(Err(status(e)));
    }
    if spine_edges(&c)?.iter().any(|e| !spines.contains(e)) {
        return Ok(Err(Error::Unsupported(
            "gluing a sheet onto shared edges leaves a new edge of more than two faces",
        )));
    }
    *lamina = outcome.lamina_edges;
    Ok(Ok((c, true)))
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

    /// The faces of `parts`, each a sheet of its own with its own edges, in one body: in the
    /// parts' order, or the last face first.
    fn taken_apart(parts: &[Body], last_first: bool) -> Body {
        session::run("taken_apart", |k| {
            let mut loose = new_brep(k, -1.0, -1.0)?;
            loose.set_tolerance(1e-5);
            let mut from: Vec<(usize, FaceId)> = Vec::new();
            for (i, part) in parts.iter().enumerate() {
                from.extend(bl::faces(&part.lock(), None)?.into_iter().map(|f| (i, f)));
            }
            if last_first {
                from.reverse();
            }
            for (i, f) in from {
                copy_faces_carrying_checked(k, &mut parts[i].lock(), &[f], &mut loose, |_, e| e)?;
            }
            loose.refresh_cached_topology();
            Ok(loose)
        })
        .map(Body::new)
        .unwrap()
    }

    /// `parts`, which touch but do not overlap, taken apart and sewn, in both orders of their
    /// faces: every face is there, the body is closed and valid, and its volume is the parts'.
    fn sews_back(what: &str, parts: &[Body]) {
        let volume: f64 = parts.iter().map(|p| p.volume(1e-9).unwrap()).sum();
        let faces: usize = parts.iter().map(|p| p.counts().unwrap()[0]).sum();
        for last_first in [false, true] {
            let loose = taken_apart(parts, last_first);
            assert_eq!(loose.counts().unwrap()[0], faces);
            let (s, closed) = stitch_at_requested_tolerance(loose, 1e-4)
                .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            let (now, n) = (s.volume(1e-9).unwrap(), s.counts().unwrap()[0]);
            assert!(
                closed && n == faces && (now - volume).abs() < 1e-6 * volume,
                "{what}, last first {last_first}: closed {closed}, {n} of {faces} faces, \
                 {now} of {volume} mm^3"
            );
            let check = s.check(crate::CheckLevel::All).unwrap();
            assert!(check.is_valid(), "{what}, last first {last_first}: {check}");
        }
    }

    /// A tube of bore `bore` (0: a rod) and radius `r` round the z axis, from `z` up by `h`.
    fn tube(bore: f64, r: f64, z: f64, h: f64) -> Body {
        let rod = |r: f64| crate::body::make_cylinder([0.0, 0.0, z], r, h).unwrap();
        if bore == 0.0 {
            return rod(r);
        }
        boolean(rod(r), rod(bore), BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    }

    fn block(from: [f64; 3], size: [f64; 3]) -> Body {
        make_box(from, size).unwrap()
    }

    /// Boxes that share whole walls, taken apart: at a shared wall's edges four faces meet, and
    /// two of them, the walls, lie on each other. Sewn edge by edge, two boxes of 500 and 700
    /// mm^3 came out as one closed solid of 200 (#40899).
    #[test]
    fn boxes_that_share_a_wall_sew_back_into_every_box() {
        all_fixes();
        let floor = |z: f64, h: f64| block([0.0, 0.0, z], [10.0, 10.0, h]);
        sews_back("5 and 7 high", &[floor(0.0, 5.0), floor(5.0, 7.0)]);
        sews_back("5 and 5 high", &[floor(0.0, 5.0), floor(5.0, 5.0)]);
        sews_back(
            "three",
            &[floor(0.0, 5.0), floor(5.0, 7.0), floor(12.0, 3.0)],
        );
        sews_back(
            "four round an edge",
            &[
                block([0.0, 0.0, 0.0], [4.0, 5.0, 6.0]),
                block([4.0, 0.0, 0.0], [7.0, 5.0, 6.0]),
                block([0.0, 5.0, 0.0], [4.0, 8.0, 6.0]),
                block([4.0, 5.0, 0.0], [7.0, 8.0, 6.0]),
            ],
        );
        sews_back(
            "one flush in the other's corner",
            &[
                block([0.0; 3], [20.0, 20.0, 5.0]),
                block([0.0, 0.0, 5.0], [10.0, 10.0, 7.0]),
            ],
        );
    }

    /// Two boxes of one footprint at the sizes measured for #40899: which of the walls at an edge
    /// the stitch glued first depended on them, so some pairs came out right and others not.
    #[test]
    fn two_boxes_of_any_size_sew_back() {
        all_fixes();
        for [x, y, low, high] in [
            [20.0, 20.0, 6.0, 9.0],
            [20.0, 20.0, 12.0, 5.0],
            [20.0, 20.0, 8.0, 8.0],
            [30.0, 30.0, 10.0, 15.0],
            [40.0, 25.0, 10.0, 15.0],
            [10.0, 10.0, 7.0, 5.0],
            [12.0, 12.0, 8.0, 20.0],
            [20.0, 25.0, 6.0, 9.0],
            [20.0, 25.0, 12.0, 5.0],
        ] {
            let boxes = [
                block([0.0; 3], [x, y, low]),
                block([0.0, 0.0, low], [x, y, high]),
            ];
            sews_back(&format!("{x} x {y}, {low} and {high} high"), &boxes);
        }
    }

    /// Twenty-seven boxes, three each way: every wall of the one in the middle is shared, so no
    /// face of its own says which of two walls is its; the boxes round it do.
    #[test]
    fn a_box_with_every_wall_shared_sews_back() {
        all_fixes();
        let at = [0.0, 2.0, 5.0];
        let size = [2.0, 3.0, 4.0];
        let mut boxes = Vec::new();
        for i in 0..27 {
            let (x, y, z) = (i % 3, i / 3 % 3, i / 9);
            boxes.push(block([at[x], at[y], at[z]], [size[x], size[y], size[z]]));
        }
        sews_back("three each way", &boxes);
    }

    /// Tubes and rods that share a cylinder or an end: closed edges, each with its own start.
    /// Of a tube in a tube (#39035) one copy of the wall between them was lost.
    #[test]
    fn tubes_that_share_a_wall_sew_back_into_every_tube() {
        all_fixes();
        let (inner, outer) = (tube(3.1, 9.5, 0.0, 4.0), tube(9.5, 13.5, 0.0, 4.0));
        sews_back("a tube in a tube", &[inner, outer]);
        let round = [(3.1, 9.5), (9.5, 13.5), (13.5, 15.0)];
        sews_back("three", &round.map(|(bore, r)| tube(bore, r, 0.0, 4.0)));
        let (rod, round) = (tube(0.0, 9.5, 0.0, 4.0), tube(9.5, 13.5, 0.0, 4.0));
        sews_back("a rod in a tube", &[rod, round]);
        let (low, high) = (tube(3.0, 9.5, 0.0, 4.0), tube(3.0, 9.5, 4.0, 3.0));
        sews_back("end to end", &[low, high]);
        let (short, long) = (tube(3.1, 9.5, 0.0, 4.0), tube(9.5, 13.5, 0.0, 6.0));
        sews_back("a longer one round a tube", &[short, long]);
        // the rod in the middle shares its side and both ends
        let [low, middle, high] = [0.0, 4.0, 8.0].map(|z| tube(0.0, 5.0, z, 4.0));
        let ring = tube(5.0, 9.0, 4.0, 4.0);
        sews_back("three rods and a ring", &[low, middle, high, ring]);
    }

    /// A point and a wire in the same body as two boxes that share a wall stay in it, where they
    /// were, and the body is then no closed solid. Sewing each box alone from its faces dropped
    /// both and called the result closed.
    #[test]
    fn a_point_and_a_wire_beside_touching_boxes_stay() {
        use crate::body::{make_point, make_wire};
        use crate::sweep::Curve;
        use solidcore::topology::vertex;
        all_fixes();
        let boxes = [
            block([0.0; 3], [10.0, 10.0, 5.0]),
            block([0.0, 0.0, 5.0], [10.0, 10.0, 7.0]),
        ];
        let loose = taken_apart(&boxes, false);
        let point = make_point([50.0, 0.0, 0.0]).unwrap();
        let (start, end) = ([50.0, 0.0, 10.0], [60.0, 0.0, 10.0]);
        let wire = make_wire(&[Curve::Line { start, end }]).unwrap();
        let sewn = |beside: &[&Body]| {
            let all: Vec<&Body> = std::iter::once(&loose)
                .chain(beside.iter().copied())
                .collect();
            let (s, closed) = stitch_at_requested_tolerance(gather(&all).unwrap(), 1e-4).unwrap();
            assert!((s.volume(1e-9).unwrap() - 1200.0).abs() < 1e-6);
            let b = s.lock();
            let mut far = Vec::new();
            for v in bl::vertices(&b, None).unwrap() {
                let p = vertex::point(&b, v).unwrap();
                if p.x > 20.0 {
                    far.push([p.x, p.y, p.z]);
                }
            }
            far.sort_by(|p, q| p.partial_cmp(q).unwrap());
            drop(b);
            (s.counts().unwrap(), far, closed)
        };
        let at = [50.0, 0.0, 0.0];
        assert_eq!(sewn(&[]), ([12, 24, 16], vec![], true));
        assert_eq!(sewn(&[&point]), ([12, 24, 17], vec![at], false));
        assert_eq!(sewn(&[&wire]), ([12, 25, 18], vec![start, end], false));
        let both = ([12, 25, 19], vec![at, start, end], false);
        assert_eq!(sewn(&[&point, &wire]), both);
    }

    /// A cube with a cube of a second material in it, whose faces have material on both sides,
    /// beside two loose boxes that share a wall: the boxes come back whole and the cube stays as it
    /// was. Taken for a cavity, the inner cube took its 64 mm^3 out of the volume.
    #[test]
    fn a_second_material_beside_touching_boxes_stays() {
        all_fixes();
        let cube = session::run("two_materials", |k| {
            let outer = create_box(k, Point3::ZERO, 10.0, 10.0, 10.0)?;
            let inner = create_box(k, Point3::new(3.0, 3.0, 3.0), 4.0, 4.0, 4.0)?;
            solidcore::boolean::api_brep::boolean_merge(k, outer, inner)
        })
        .map(Body::new)
        .unwrap();
        let between = |b: &Body| faces_between_material(&b.lock()).unwrap().len();
        assert_eq!((cube.counts().unwrap()[0], between(&cube)), (12, 6));
        let boxes = [
            block([50.0, 0.0, 0.0], [10.0, 10.0, 5.0]),
            block([50.0, 0.0, 5.0], [10.0, 10.0, 7.0]),
        ];
        let all = gather(&[&cube, &taken_apart(&boxes, false)]).unwrap();
        let (s, _) = stitch_at_requested_tolerance(all, 1e-4).unwrap();
        assert_eq!((s.counts().unwrap()[0], between(&s)), (24, 6));
        let volume = s.volume(1e-9).unwrap();
        assert!((volume - 2200.0).abs() < 1e-6, "{volume}");
    }

    /// Two blocks that share an edge, one turned a little into the other, are refused: sewn, they
    /// would hold that wedge twice. Down to a tenth of a degree or so, where the wedge is far wider
    /// at its end than the stitch's tolerance (#42975 review). So is a thin prism alone, that wedge
    /// cut out, in the block whose edge it shares.
    #[test]
    fn two_blocks_turned_a_little_into_each_other_are_refused() {
        all_fixes();
        for wedge in [0.02_f64, 0.005, 0.002] {
            let into = block([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
            // A quarter turn puts it beside the first block; `wedge` less leaves it that far inside.
            let turn = std::f64::consts::FRAC_PI_2 - wedge;
            let (sin, cos) = (turn.sin(), turn.cos());
            into.transform(&[
                [cos, sin, 0.0, 0.0],
                [-sin, cos, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ])
            .unwrap();
            let first = || block([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
            let turned = into.copy().unwrap();
            let prism = boolean(first(), turned, BooleanOp::Intersect)
                .unwrap()
                .unwrap();
            for (what, other) in [("block", into), ("prism", prism)] {
                let boxes = [first(), other];
                for last_first in [false, true] {
                    let sewn = stitch_at_requested_tolerance(taken_apart(&boxes, last_first), 1e-4);
                    assert!(
                        sewn.is_err(),
                        "{what}, {wedge}: {:?}",
                        sewn.map(|(b, closed)| (b.volume(1e-6), closed))
                    );
                }
            }
        }
    }

    /// Solids sewn each alone are listed as sewing them all in one go lists them, faces, edges and
    /// vertices, so of two walls that lie on each other a pick means the same one either way.
    #[test]
    fn touching_solids_are_listed_as_sewn_in_one_go() {
        all_fixes();
        let wide = |z: f64, h: f64| block([0.0, 0.0, z], [20.0, 25.0, h]);
        let cube = |x: f64, d: f64| block([x, 0.0, 0.0], [d, d, d]);
        for (what, parts) in [
            ("low on high", vec![wide(0.0, 6.0), wide(6.0, 9.0)]),
            ("high on low", vec![wide(0.0, 12.0), wide(12.0, 5.0)]),
            ("two cubes", vec![cube(0.0, 10.0), cube(10.0, 10.0)]),
            ("a small cube", vec![cube(0.0, 10.0), cube(10.0, 5.0)]),
            (
                "three",
                vec![wide(0.0, 5.0), wide(5.0, 7.0), wide(12.0, 3.0)],
            ),
            (
                "rod in tube",
                vec![tube(0.0, 5.0, 0.0, 9.0), tube(5.0, 8.0, 0.0, 9.0)],
            ),
        ] {
            for last_first in [false, true] {
                let loose = taken_apart(&parts, last_first);
                let how = How {
                    requested: true,
                    apart: true,
                    ..How::construction(1e-4)
                };
                let lists = |b: &Brep, entities: Vec<EntityRef>| -> Vec<usize> {
                    let first = |e| history::tags(b, e).into_iter().min().unwrap();
                    entities.into_iter().map(first).collect()
                };
                let faces = |b: &Brep| {
                    let faces = b.face_list().iter().map(|&f| EntityRef::Face(f)).collect();
                    lists(b, faces)
                };
                session::run("touching_solids_are_listed_as_sewn_in_one_go", |k| {
                    let mut b = loose.lock();
                    let Shells::Apart(shells) = shells_apart(k, &mut b, how.tolerance)? else {
                        panic!("{what}, last first {last_first}: not told apart");
                    };
                    history::tag_all(&mut b).unwrap();
                    let whole = brep_copy(k, &b)?;
                    let whole = sewn(k, whole, how, &[])?.unwrap().brep;
                    let mut all = touching_shells_sewn(k, &mut b, shells, how)?.unwrap();
                    let copy = brep_copy(k, &b)?;
                    let own = faces(&all);
                    let taken = listed_as_sewn_whole(k, &mut all, copy, how)?;
                    assert!(taken, "{what}, last first {last_first}: kept its own order");
                    assert_eq!(
                        faces(&all),
                        faces(&whole),
                        "{what}, last first {last_first}"
                    );
                    println!(
                        "{what}, last first {last_first}: changed {}",
                        own != faces(&all)
                    );
                    Ok(())
                })
                .unwrap();
            }
        }
    }

    /// Whether [`touching_shells_sewn`] tells the solids in `loose` apart.
    fn told_apart(loose: &Body) -> bool {
        session::run("told_apart", |k| {
            let mut b = loose.lock();
            let how = How {
                requested: true,
                apart: true,
                ..How::construction(1e-4)
            };
            match shells_apart(k, &mut b, how.tolerance)? {
                Shells::Apart(shells) => touching_shells_sewn(k, &mut b, shells, how),
                Shells::Alone | Shells::Unclear => Ok(None),
            }
        })
        .unwrap()
        .is_some()
    }

    /// A box that crosses the inner wall of an angle bracket, in whose bounding box it lies: some
    /// of its faces are in the bracket's material and some are not, so it is neither the bracket's
    /// cavity nor a solid beside it, and nothing is taken for either. The first face asked decided.
    #[test]
    fn a_box_half_in_another_solid_is_no_cavity() {
        all_fixes();
        let boxes = [
            block([50.0, 0.0, 0.0], [10.0, 10.0, 5.0]),
            block([50.0, 0.0, 5.0], [10.0, 10.0, 7.0]),
        ];
        let boxes = taken_apart(&boxes, false);
        let notch = block([4.0, 4.0, -1.0], [20.0, 20.0, 12.0]);
        let bracket = boolean(block([0.0; 3], [10.0; 3]), notch, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let clear = block([5.0, 5.0, 3.0], [2.0, 2.0, 2.0]);
        assert!(told_apart(&gather(&[&bracket, &clear, &boxes]).unwrap()));
        for x in [3.0, 2.5] {
            let across = block([x, 5.0, 3.0], [2.0, 2.0, 2.0]);
            let all = gather(&[&bracket, &across, &boxes]).unwrap();
            assert!(!told_apart(&all), "at {x}");
        }
    }

    /// The wall z = `bulge` f(x / 10) f(y / 10) over [0, 10]^2 with f(t) = t (1 - t) (t - 0.45)^2,
    /// exact: 0 all round, and 0 along the lines x = 4.5 and y = 4.5.
    fn bulged(bulge: f64) -> Surface {
        use solidcore::nurbs::b_spline_curve::KnotType;
        use solidcore::nurbs::b_spline_surface::{
            BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
        };
        let f = [0.0, 0.050_625, -0.0825, 0.075_625, 0.0];
        let at = [0.0, 2.5, 5.0, 7.5, 10.0];
        let points: Vec<Point3> = (0..25)
            .map(|n| (n / 5, n % 5))
            .map(|(i, j)| Point3::new(at[i], at[j], bulge * f[i] * f[j]))
            .collect();
        let wall = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 4,
            v_degree: 4,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[5, 5],
            v_multiplicities: &[5, 5],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        });
        Surface::from(wall.unwrap())
    }

    /// Two boxes, 5 and 7 high, that meet at z = 0 in free-form walls. Where both have the same
    /// bulged wall, or two within the tolerance, they are told apart and keep their 1200 mm^3.
    /// Where one wall is flat and the other bulged by 0.4 mm, the two have the same edges and the
    /// same points along their middle lines, but giving each box the other's wall would change
    /// both: nothing is guessed. Three points of one wall on the other had been enough.
    #[test]
    fn two_walls_with_the_same_edges_alone_are_not_taken_for_one() {
        all_fixes();
        let boxes = |low: f64, high: f64| {
            let parts = [
                (block([0.0, 0.0, -5.0], [10.0, 10.0, 5.0]), low),
                (block([0.0; 3], [10.0, 10.0, 7.0]), high),
            ];
            session::run("walls", |k| {
                let mut loose = new_brep(k, -1.0, -1.0)?;
                loose.set_tolerance(1e-5);
                for (part, bulge) in &parts {
                    let mut b = part.lock();
                    for f in bl::faces(&b, None)? {
                        let inside = face_p2::interior_line_samples(k, &mut b, f, 0.45)?;
                        if inside.iter().any(|p| p.z.abs() > 1e-9) {
                            copy_faces_carrying_checked(k, &mut b, &[f], &mut loose, |_, e| e)?;
                        }
                    }
                    create_face_from_surface(k, &mut loose, &bulged(*bulge))?;
                }
                loose.refresh_cached_topology();
                Ok(loose)
            })
            .map(Body::new)
            .unwrap()
        };
        for (low, high) in [(0.0, 0.0), (1000.0, 1000.0), (1000.0, 1000.01)] {
            let loose = boxes(low, high);
            assert_eq!(loose.counts().unwrap()[0], 12);
            assert!(told_apart(&loose), "{low} and {high}");
            let (s, closed) = stitch_at_requested_tolerance(loose, 1e-4).unwrap();
            let volume = s.volume(1e-9).unwrap();
            assert!(closed && (volume - 1200.0).abs() < 1e-3, "{volume}");
        }
        assert!(!told_apart(&boxes(0.0, 1000.0)));
        assert!(!told_apart(&boxes(1000.0, 0.0)));
    }

    /// A block with a cavity, a box beside it on a whole wall, and a box lying on the cavity's
    /// floor and filling it to half its height: the cavity is a closed shell too, and stays void.
    /// The kernel's check, whose rays from the cavity go through the shared walls, finds it
    /// inside its block, also with a box on each side.
    #[test]
    fn a_cavity_beside_a_shared_wall_stays_empty() {
        all_fixes();
        let hollow = || {
            let hole = block([3.0; 3], [4.0; 3]);
            let whole = block([0.0; 3], [10.0; 3]);
            boolean(whole, hole, BooleanOp::Subtract).unwrap().unwrap()
        };
        let beside = || block([10.0, 0.0, 0.0], [5.0, 10.0, 10.0]);
        sews_back("a box beside", &[hollow(), beside()]);
        let half = block([3.0; 3], [4.0, 4.0, 2.0]);
        sews_back("a box in the cavity", &[hollow(), half, beside()]);
        // every way out of the cavity leads through a shared wall
        let wall = [10.0, 10.0, 2.0];
        let round = [
            hollow(),
            block([0.0, 0.0, 10.0], wall),
            block([0.0, 0.0, -2.0], wall),
            block([10.0, 0.0, 0.0], [2.0, 10.0, 10.0]),
            block([-2.0, 0.0, 0.0], [2.0, 10.0, 10.0]),
            block([0.0, 10.0, 0.0], [10.0, 2.0, 10.0]),
            block([0.0, -2.0, 0.0], [10.0, 2.0, 10.0]),
        ];
        sews_back("a box on each side", &round);
    }
}
