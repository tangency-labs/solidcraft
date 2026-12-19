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

use crate::boolean::api_brep::boolean;
use crate::error::offset::OffsetFailure;
use crate::error::{EntityRef, Reason};
use crate::geom::a_object::BooleanOperation;
use crate::kernel::Kernel;
use crate::topology::brep::p1::{faces, regions};
use crate::topology::brep::p3::{
    brep_copy, brep_copy_mapped, delete_face, with_kernel_callbacks, DeleteFaceOptions,
};
use crate::topology::face::p2::face_side_regions;
use crate::topology::topology_traverser::Marks;
use crate::topology::{Brep, FaceId, RegionId};
use crate::Result;

use super::p2::{offset_brep_simple, OffsetOptions, ShellOptions};
use crate::offset::thin_features::shell_brep;
use crate::offset::wall_room::{shell_wall_room_of_proved, WallRoom};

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

/// `b` offset by `options.distance` shell by shell ([module](self)); `None` for a body without
/// cavities, or with cavities this does not take ([`cavities`]), which the executive offsets
/// whole.
///
/// # Errors
///
/// Those of the copies, the face deletion, the offsets and the difference.
pub fn offset_by_shell(k: &mut Kernel, b: &Brep, options: OffsetOptions) -> Result<Option<Brep>> {
    let count = cavities(b)?.len();
    if count == 0 {
        return Ok(None);
    }
    // the solid inside the outer shell: every cavity wall deleted
    let mut outer = without_faces(k, b, |c, voids, f| borders(c, f, voids))?;
    let mut grown = offset_brep_simple(k, &mut outer, options)?;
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
///   the outer solid, with every cavity then emptied.
/// - **Outward (`options.offset.distance > 0`, solidcraft#33622):** the outer shell's solid
///   shelled outward by itself, united with each cavity shelled inward by `wall = distance` (or
///   filled solid when the cavity has no room left for a `wall`-thick inward shell).
///
/// `None` for a zero distance, a sheet's shell (`!options.create_offset_solid`), a body without
/// cavities or with cavities this does not take ([`cavities`]), and an open face that is a
/// cavity's wall: those shell as before.
///
/// # Errors
///
/// Those of the copies, the face deletion, the outer solid's shell ([`shell_brep`]), the room
/// check, the cavities' offsets/shells and the booleans.
pub fn shell_by_shell(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
) -> Result<Option<Brep>> {
    let distance = options.offset.distance;
    if distance == 0.0 || !distance.is_finite() || !options.create_offset_solid {
        return Ok(None);
    }
    let voids = cavities(b)?;
    if voids.is_empty() {
        return Ok(None);
    }
    for &f in open {
        if borders(b, f, &voids)? {
            return Ok(None);
        }
    }
    // the solid inside the outer shell, every cavity wall deleted, and its faces that are open
    let (outer, open_in_outer) = {
        let (mut c, map) = brep_copy_mapped(k, b)?;
        c.set_editing_enabled(true);
        let copied_voids = void_regions(&c)?;
        let mut gone = Vec::new();
        let mut opened = Vec::new();
        for f in faces(&c, None)? {
            if borders(&c, f, &copied_voids)? {
                gone.push(f);
            } else if let Some(EntityRef::Face(from)) = map.get_at(Some(EntityRef::Face(f)))? {
                if open.contains(&from) {
                    opened.push(f);
                }
            }
        }
        delete_faces(k, &mut c, &gone)?;
        all_material(&mut c)?;
        (c, opened)
    };
    if open_in_outer.len() != open.len() {
        return Ok(None);
    }
    let mut made = shell_brep(k, &outer, options, &open_in_outer)?;
    if distance > 0.0 {
        let wall = distance;
        let inward = ShellOptions {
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
            let piece = match shell_brep(k, &cavity, inward, &[]) {
                Ok(hollow) => hollow,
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
        return Ok(Some(made));
    }
    let wall = -distance;
    let mut emptied = Vec::new();
    for i in 0..voids.len() {
        // the cavity as a solid: every face but its walls deleted
        let mut cavity = without_faces(k, b, |c, voids, f| {
            Ok(!borders(c, f, voids.get(i..=i).unwrap_or_default())?)
        })?;
        let grown = offset_brep_simple(
            k,
            &mut cavity,
            OffsetOptions {
                distance: wall,
                ..options.offset
            },
        )?;
        let within = brep_copy(k, &outer)?;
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
    Ok(Some(made))
}
