//! A solid with cavities offset shell by shell (not upstream, tangency-labs/solidcore#3526).
//!
//! A rolling-ball offset grows a body by a ball: it is the space outside the body shrunk by the
//! ball, turned inside out. The space outside a solid with cavities is the outside of its outer
//! shell and the cavities, apart from each other, and a ball (connected) that fits in it fits in
//! one of them, so the space shrinks part by part. The offset is the outer shell's solid offset
//! by the distance with each cavity, as a solid of its own, offset by minus the distance taken
//! out of it. A cavity that shrinks to nothing leaves no hole; one that grows through the outer
//! wall opens it, as the difference makes it. A sharp offset moves a cavity's faces the same way
//! and takes the same steps. The executive offsets every face of the body at once and its merge
//! keeps the outer shell's offset alone: the cavity was lost.
//!
//! A shell with a wall inward is taken shell by shell too (solidcraft#32524,
//! [`shell_by_shell`]): the executive's inset of every face at once kept the region between the
//! outer shell's inset and the cavity's, and the cavity's own walls were not in the result, so
//! the cavity came back full of material.
//!
//! A shell with a wall outward is taken shell by shell for the same reason (solidcraft#33622):
//! the executive's merged offset kept every finite region and deleted the shrunk cavity's walls
//! before `shell_difference`, so each sealed void came back filled solid instead of hollowed by
//! the wall thickness grown inward into the void.
//!
//! A hollow that touches the outside at a point is a cavity too (solidcraft#38713), also in a
//! body read from a record, which lists its walls with the outside's
//! ([`touching_cavities_apart`]).
//!
//! Faces moved by a distance where such a hollow touches the outside are moved shell by shell too
//! (solidcraft#38844, [`offset_faces_by_shell`]): the corner of the hollow and the corner it
//! touches go two ways, and the move of the whole body keeps the one vertex they share.

use crate::boolean::api_brep::boolean;
use crate::error::offset::OffsetFailure;
use crate::error::{EntityRef, Reason, SolidError};
use crate::geom::a_object::BooleanOperation;
use crate::kernel::Kernel;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::outer_shells::outer_shells;
use crate::topology::brep::p1::{faces, regions, vertices};
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::brep::p3::{
    brep_copy, brep_copy_with_source_map, delete_face, with_kernel_callbacks, DeleteFaceOptions,
};
use crate::topology::brep::touching_cavities::touching_cavities_apart;
use crate::topology::face::p2::face_side_regions;
use crate::topology::shell::shell_region;
use crate::topology::topology_traverser::Marks;
use crate::topology::vertex;
use crate::topology::{Brep, FaceId, RegionId, VertexId};
use crate::Result;

use super::p2::{offset_brep_simple, OffsetOptions, ShellOptions};
use crate::mass::enclosure::{volume_sign, VolumeSign};
use crate::offset::offset_faces::OffsetFacesExecutive;
use crate::offset::thin_features::{shell_brep_noted, ShellNotes};
use crate::offset::wall_room::{face_offset_room_of_proved, shell_wall_room_of_proved, WallRoom};

/// The bounded regions of `b` that are empty space.
fn void_regions(b: &Brep) -> Result<Vec<RegionId>> {
    let infinite = b.infinite_region();
    Ok(regions(b, None)?
        .into_iter()
        .filter(|&r| Some(r) != infinite && b.region(r).is_ok_and(|g| g.is_void() == 1))
        .collect())
}

/// The cavities of `b` when it is a solid of one material region whose cavities are each
/// bounded by one shell (empty space with nothing inside it); none otherwise (several material
/// regions, a solid inside a hollow), so such a body offsets as before.
fn cavities(b: &Brep) -> Result<Vec<RegionId>> {
    let infinite = b.infinite_region();
    let mut material = 0;
    for r in regions(b, None)? {
        if Some(r) != infinite && b.region(r)?.is_void() == 0 {
            material += 1;
        }
    }
    let voids = void_regions(b)?;
    for &v in &voids {
        if b.region(v)?.get_shells(None, |_, _| Ok(false))?.len() != 1 {
            return Ok(Vec::new());
        }
    }
    Ok(if material == 1 { voids } else { Vec::new() })
}

/// Whether face `f` of `c` bounds one of the regions `rs`.
fn borders(c: &Brep, f: FaceId, rs: &[RegionId]) -> Result<bool> {
    Ok(face_side_regions(c, f)?
        .iter()
        .flatten()
        .any(|r| rs.contains(r)))
}

/// Deletes the faces `gone` of `c` with their edges and vertices; the regions on a deleted
/// face's two sides become one.
fn delete_faces(k: &mut Kernel, c: &mut Brep, gone: &[FaceId]) -> Result<()> {
    with_kernel_callbacks(k, c, |k, c, env| {
        let mut marks = Marks::default();
        for &f in gone {
            delete_face(
                k,
                c,
                env,
                &mut marks,
                f,
                DeleteFaceOptions {
                    delete_edges_vertices: true,
                    ..DeleteFaceOptions::default()
                },
            )?;
        }
        Ok(())
    })
}

/// Makes every region of `c` but the infinite one material.
fn all_material(c: &mut Brep) -> Result<()> {
    let infinite = c.infinite_region();
    for r in regions(c, None)? {
        c.region_mut(r)?.set_is_void(i32::from(Some(r) == infinite));
    }
    Ok(())
}

/// A copy of `b` with the faces `drop` names (in the copy, given its cavities) deleted, the
/// regions on their two sides merged into one, and every region but the infinite one made
/// material: what is left is the solid the kept shell bounds.
fn without_faces(
    k: &mut Kernel,
    b: &Brep,
    drop: impl Fn(&Brep, &[RegionId], FaceId) -> Result<bool>,
) -> Result<Brep> {
    let mut c = brep_copy(k, b)?;
    c.set_editing_enabled(true);
    let voids = void_regions(&c)?;
    let mut gone = Vec::new();
    for f in faces(&c, None)? {
        if drop(&c, &voids, f)? {
            gone.push(f);
        }
    }
    delete_faces(k, &mut c, &gone)?;
    all_material(&mut c)?;
    Ok(c)
}

/// Puts every region's outer shell first in its list, where the validity check looks for it. A
/// boolean does so itself, but not for a result that touches itself along an edge.
fn put_outer_shells_first(b: &mut Brep) -> Result<()> {
    for (region, outer) in outer_shells(b)? {
        // The sort is stable: the other shells keep their order.
        b.region_mut(region)?.shells.sort_by_key(|&s| s != outer);
    }
    Ok(())
}

/// `b` offset by `options.distance` shell by shell ([module](self)); `None` for a body without
/// cavities, or with cavities this does not take ([`cavities`]), which the executive offsets
/// whole.
///
/// # Errors
///
/// Those of the copies, the face deletion, the offsets and the difference.
pub fn offset_by_shell(k: &mut Kernel, b: &Brep, options: OffsetOptions) -> Result<Option<Brep>> {
    let parted = touching_cavities_apart(k, b)?;
    let b = parted.as_ref().unwrap_or(b);
    let count = cavities(b)?.len();
    if count == 0 {
        return Ok(None);
    }
    // the solid inside the outer shell: every cavity wall deleted
    let mut outer = without_faces(k, b, |c, voids, f| borders(c, f, voids))?;
    let mut grown = offset_brep_simple(k, &mut outer, options)?;
    if faces(&grown, None)?.is_empty() {
        // moved in past its middle (solidcraft#39494): nothing is left to take the cavities from
        return Ok(Some(grown));
    }
    for i in 0..count {
        // the cavity as a solid: every face but its walls deleted
        let mut cavity = without_faces(k, b, |c, voids, f| {
            Ok(!borders(c, f, voids.get(i..=i).unwrap_or_default())?)
        })?;
        let shrunk = offset_brep_simple(
            k,
            &mut cavity,
            OffsetOptions {
                distance: -options.distance,
                ..options
            },
        )?;
        if faces(&shrunk, None)?.is_empty() {
            continue;
        }
        grown = boolean(k, grown, shrunk, BooleanOperation::Difference)?.result;
    }
    Ok(Some(grown))
}

/// `b` shelled shell by shell ([module](self)), `open` its faces left open:
/// - **Inward (`options.offset.distance < 0`, solidcraft#32524):** the outer shell's solid shelled
///   by itself, plus a skin of thickness `wall = -distance` grown around each cavity clipped to
///   its own piece, with every cavity then emptied.
/// - **Outward (`options.offset.distance > 0`, solidcraft#33622):** the outer shell's solid
///   shelled outward by itself, united with each cavity shelled inward by `wall = distance` (or
///   filled solid when the cavity has no room left for a `wall`-thick inward shell).
///
/// `None` for a zero distance, a sheet's shell (`!options.create_offset_solid`), a body without
/// cavities, a cavity containing another solid, an open face that is a cavity's wall, and
/// outward also a body of several pieces ([`cavities`]): those shell as before. With it, what
/// the shells made otherwise than asked.
///
/// # Errors
///
/// Those of the copies, the face deletion, the outer solid's shell ([`shell_brep_noted`]),
/// the room check, the cavities' offsets/shells and the booleans.
pub fn shell_by_shell(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
) -> Result<Option<(Brep, ShellNotes)>> {
    let distance = options.offset.distance;
    if distance == 0.0 || !distance.is_finite() || !options.create_offset_solid {
        return Ok(None);
    }
    let parted = touching_cavities_apart(k, b)?;
    let b = parted.as_ref().unwrap_or(b);
    let inward = distance < 0.0;
    let voids = if inward {
        void_regions(b)?
    } else {
        cavities(b)?
    };
    if voids.is_empty() {
        return Ok(None);
    }
    // A hollow can share a vertex with the outside. Its walls still have one
    // material neighbour, even when other pieces have outside shells of their own.
    let mut hollows = Vec::new();
    for &v in voids.iter().filter(|_| inward) {
        let &[shell] = b.region(v)?.shells.as_slice() else {
            return Ok(None);
        };
        let &[mate] = b.shell(shell)?.mated_shells(k, b)?.as_slice() else {
            return Ok(None);
        };
        let Some(owner) = shell_region(b, mate)? else {
            return Ok(None);
        };
        if b.region(owner)?.is_void() != 0 {
            return Ok(None);
        }
        hollows.push((v, owner));
    }
    // Shell all the exteriors together so pieces thinner than two walls stay solid.
    let outer = part(k, b, open, |c, f| Ok(!borders(c, f, &voids)?))?;
    if outer.selected.len() != open.len() {
        return Ok(None);
    }
    let (mut made, mut notes) = shell_brep_noted(k, &outer.solid, options, &outer.selected)?;
    if !inward {
        let wall = distance;
        let into_cavity = ShellOptions {
            offset: OffsetOptions {
                distance: -wall,
                ..options.offset
            },
            ..options
        };
        for i in 0..voids.len() {
            // the cavity as a solid: every face but its walls deleted
            let mut cavity = without_faces(k, b, |c, voids, f| {
                Ok(!borders(c, f, voids.get(i..=i).unwrap_or_default())?)
            })?;
            // A wall grown outward from the solid's cavity faces grows inward into the cavity
            // solid: try the inward shell first so a narrow valid void (down to the kernel's
            // zone tolerance) is never skipped by the room search. Fill the cavity solid only
            // when the inward shell proves no cavity (`ShellLeavesNoCavity`), or when it fails
            // because the inset walls crossed past each other and the zone-tolerance sealed
            // room check (`shell_wall_room_of_proved`, margin = zone tolerance) finds no witness.
            let piece = match shell_brep_noted(k, &cavity, into_cavity, &[]) {
                Ok((hollow, in_cavity)) => {
                    notes.walls.extend(in_cavity.walls);
                    notes.sharp_inside.extend(in_cavity.sharp_inside);
                    hollow
                }
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(e)
                    if matches!(
                        e.failure().map(|f| &f.reason),
                        Some(Reason::Offset(OffsetFailure::ShellLeavesNoCavity { .. }))
                    ) =>
                {
                    cavity
                }
                Err(e) => match shell_wall_room_of_proved(k, &mut cavity, &[], wall)? {
                    WallRoom::NotShown {
                        unproved: false, ..
                    } => cavity,
                    WallRoom::Room { .. }
                    | WallRoom::NoWalls
                    | WallRoom::NotShown { unproved: true, .. }
                    | WallRoom::Unmeasurable { .. } => return Err(e),
                },
            };
            if !faces(&piece, None)?.is_empty() {
                made = boolean(k, made, piece, BooleanOperation::Union)?.result;
            }
        }
        put_outer_shells_first(&mut made)?;
        return Ok(Some((made, notes)));
    }
    let wall = -distance;
    let mut emptied = Vec::new();
    for (v, owner) in hollows {
        let mut cavity = part(k, b, &[], |c, f| borders(c, f, &[v]))?.solid;
        let grown = offset_brep_simple(
            k,
            &mut cavity,
            OffsetOptions {
                distance: wall,
                ..options.offset
            },
        )?;
        // The expanded wall can reach through a gap into a different piece's opening.
        let within = part(k, b, &[], |c, f| {
            Ok(borders(c, f, &[owner])? && !borders(c, f, &voids)?)
        })?
        .solid;
        let skin = boolean(k, grown, within, BooleanOperation::Intersection)?.result;
        if !faces(&skin, None)?.is_empty() {
            made = boolean(k, made, skin, BooleanOperation::Union)?.result;
        }
        emptied.push(cavity);
    }
    // every cavity goes after every skin is there: the skin of one cavity reaches into another
    // that is nearer than the wall, and would fill part of it again
    for cavity in emptied {
        made = boolean(k, made, cavity, BooleanOperation::Difference)?.result;
    }
    put_outer_shells_first(&mut made)?;
    Ok(Some((made, notes)))
}

/// The faces `picked` of the solid `b` moved by `distance` along their outward normals, where a
/// cavity touches another shell and a picked face ends there: every cavity moved as a solid of
/// its own, by minus the distance, and taken out of the rest ([module](self)). Every one, since
/// one beside it may touch it, or grow through the outside. One proved to close leaves nothing. `b` is only read. `None` for a body
/// that moves whole: one without such a cavity, one a part of which does not move by itself, one
/// with a cavity not shown to have anything left once moved, and one whose parts then touch along an edge
/// (a hollow's side moved along the pocket's corner), which their difference joins into an edge
/// of four faces.
///
/// # Errors
///
/// A cancellation or spent fuel; no other failure, after which the body still moves whole.
pub fn offset_faces_by_shell(
    k: &mut Kernel,
    b: &Brep,
    picked: &[FaceId],
    distance: f64,
) -> Result<Option<Brep>> {
    match moved_apart(k, b, picked, distance) {
        Err(e) if e.is_cancelled() || matches!(e, SolidError::OutOfFuel { .. }) => Err(e),
        Err(_) => Ok(None),
        made => made,
    }
}

/// [`offset_faces_by_shell`], with every failure.
fn moved_apart(k: &mut Kernel, b: &Brep, picked: &[FaceId], distance: f64) -> Result<Option<Brep>> {
    let parted = touching_cavities_apart(k, b)?;
    let b = parted.as_ref().unwrap_or(b);
    let apart = cavities(b)?;
    let mut touches = false;
    for &v in &apart {
        touches = touches || touches_where_moved(b, v, picked)?;
    }
    if !touches {
        return Ok(None);
    }
    let (mut made, room) =
        part(k, b, picked, |c, f| Ok(!borders(c, f, &apart)?))?.moved(k, distance)?;
    if !room {
        return Ok(None);
    }
    for &v in &apart {
        let hollow = part(k, b, picked, |c, f| borders(c, f, &[v]))?;
        if hollow.closes(k, distance)? {
            continue;
        }
        let (cavity, room) = hollow.moved(k, -distance)?;
        if !room {
            return Ok(None);
        }
        made = boolean(k, made, cavity, BooleanOperation::Difference)?.result;
    }
    Ok(is_manifold_solid(&made)?.then_some(made))
}

/// Whether a wall of the cavity `v` and a face of another shell share a vertex where a face of
/// `picked` ends.
fn touches_where_moved(b: &Brep, v: RegionId, picked: &[FaceId]) -> Result<bool> {
    let mut seen: Vec<VertexId> = Vec::new();
    for f in faces(b, None)? {
        if !borders(b, f, &[v])? {
            continue;
        }
        for corner in crate::topology::face::p4::vertices(b, f, None, false, None)? {
            if seen.contains(&corner) {
                continue;
            }
            seen.push(corner);
            let there = vertex::faces(b, corner)?;
            let mut shared = false;
            for &g in &there {
                shared |= !borders(b, g, &[v])?;
            }
            if shared && there.iter().any(|g| picked.contains(g)) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// A solid bounded by some of a body's faces, and the faces selected to open or move.
struct Part {
    solid: Brep,
    selected: Vec<FaceId>,
}

impl Part {
    /// Whether nothing of the solid is left once its faces move in by `distance`: all of them
    /// move, all are planes, and the solid lies between two planes along one of them that are no
    /// more than twice the distance apart. A line across that slab meets the faces on both sides
    /// of any point of the solid, one of them no farther than the distance, so no point is
    /// deeper than it.
    fn closes(&self, k: &Kernel, distance: f64) -> Result<bool> {
        let b = &self.solid;
        let all = faces(b, None)?;
        if distance <= 0.0 || self.selected.len() != all.len() {
            return Ok(false);
        }
        let mut normals = Vec::new();
        for f in all {
            match b.face(f)?.surface.as_ref().map(Surface::kind) {
                Some(SurfaceKind::Plane(p)) => {
                    let at = p.position();
                    normals.push((at.origin(), at.z_axis()));
                }
                _ => return Ok(false),
            }
        }
        let mut corners = Vec::new();
        for v in vertices(b, None)? {
            corners.push(b.vertex(v)?.point);
        }
        // (closer than the kernel tells two points apart is nothing left)
        let most = 2.0 * distance + k.tolerances.zone_tol_3d;
        Ok(normals.iter().any(|&(origin, normal)| {
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for &p in &corners {
                let at = (p - origin).dot(normal);
                lo = lo.min(at);
                hi = hi.max(at);
            }
            hi - lo <= most
        }))
    }

    /// The solid with its faces moved by `distance`, and whether there was room for it: a point
    /// deeper than an inward move behind every moving face, and a volume proved positive.
    fn moved(mut self, k: &mut Kernel, distance: f64) -> Result<(Brep, bool)> {
        if self.selected.is_empty() {
            return Ok((self.solid, true));
        }
        if distance < 0.0 {
            let room = face_offset_room_of_proved(k, &mut self.solid, &self.selected, -distance)?;
            if !matches!(room, WallRoom::Room { .. }) {
                return Ok((self.solid, false));
            }
        }
        OffsetFacesExecutive::new().offset_faces(k, &mut self.solid, &self.selected, distance)?;
        let solid = matches!(volume_sign(k, &mut self.solid)?, VolumeSign::Positive(_));
        Ok((self.solid, solid))
    }
}

/// A copy of the solid bounded by the faces that `keep` selects, with the surviving
/// faces of `picked` mapped to the copy for opening or moving.
fn part(
    k: &mut Kernel,
    b: &Brep,
    picked: &[FaceId],
    keep: impl Fn(&Brep, FaceId) -> Result<bool>,
) -> Result<Part> {
    let (mut solid, map) = brep_copy_with_source_map(k, b)?;
    solid.set_editing_enabled(true);
    let mut gone = Vec::new();
    let mut selected = Vec::new();
    for f in faces(&solid, None)? {
        match map.get_at(Some(EntityRef::Face(f)))? {
            Some(EntityRef::Face(from)) if keep(b, from)? => {
                if picked.contains(&from) {
                    selected.push(f);
                }
            }
            _ => gone.push(f),
        }
    }
    delete_faces(k, &mut solid, &gone)?;
    all_material(&mut solid)?;
    solid.refresh_cached_topology();
    Ok(Part { solid, selected })
}
