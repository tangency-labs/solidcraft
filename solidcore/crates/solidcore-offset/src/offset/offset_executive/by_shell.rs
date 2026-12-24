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
//! A body of several solids apart from each other (or one inside another's hollow) with a cavity
//! in any of them is shelled solid by solid first: a wall inward is the space within it of the
//! faces around the same material, so one solid's wall does not depend on another. Taken
//! together, such a body went the executive's way and lost its cavities as above.
//!
//! A hollow that touches the outside at a point is a cavity too (solidcraft#38713), also in a
//! body read from a record, which lists its walls with the outside's
//! ([`touching_cavities_apart`]).

use crate::boolean::api_brep::boolean;
use crate::geom::a_object::BooleanOperation;
use crate::kernel::Kernel;
use crate::topology::brep::outer_shells::outer_shells;
use crate::topology::brep::p1::{faces, regions};
use crate::topology::brep::p3::{
    brep_copy, brep_copy_mapped, delete_face, with_kernel_callbacks, DeleteFaceOptions,
};
use crate::topology::brep::touching_cavities::touching_cavities_apart;
use crate::topology::face::p2::face_side_regions;
use crate::topology::topology_traverser::Marks;
use crate::topology::{Brep, FaceId, RegionId};
use crate::Result;

use super::p2::{offset_brep_simple, OffsetOptions, ShellOptions};
use crate::error::EntityRef;
use crate::offset::thin_features::{shell_brep_with_walls, ThickWall};
use crate::offset::wall_room::{shell_wall_room, WallRoom};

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

/// The regions of `b` that are material.
fn material_regions(b: &Brep) -> Result<Vec<RegionId>> {
    let infinite = b.infinite_region();
    Ok(regions(b, None)?
        .into_iter()
        .filter(|&r| Some(r) != infinite && b.region(r).is_ok_and(|g| g.is_void() == 0))
        .collect())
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

/// A body and its faces a shell leaves open.
type WithOpen = (Brep, Vec<FaceId>);

/// A copy of `b` open for editing, and the copies in it of the faces `open` of `b` (the copy
/// numbers its faces afresh, so they are found through the copy's map, never by id).
fn copy_with_open(k: &mut Kernel, b: &Brep, open: &[FaceId]) -> Result<WithOpen> {
    let (mut c, copies) = brep_copy_mapped(k, b)?;
    c.set_editing_enabled(true);
    let mut opened = Vec::new();
    for &f in open {
        if let Some(EntityRef::Face(copy)) = copies.get_at(Some(EntityRef::Face(f)))? {
            opened.push(copy);
        }
    }
    Ok((c, opened))
}

/// The solids of `b` ([`material_regions`]) each as a body of its own, with the faces of it
/// that are copies of `open`. `None` where a face of `b` has material on both sides, or an open
/// face is on none of the solids: the solids are then not apart.
fn solids_apart(k: &mut Kernel, b: &Brep, open: &[FaceId]) -> Result<Option<Vec<WithOpen>>> {
    let count = material_regions(b)?.len();
    let mut solids = Vec::new();
    let mut opened_in_all = 0;
    for i in 0..count {
        let (mut c, mut opened) = copy_with_open(k, b, open)?;
        let material = material_regions(&c)?;
        let Some(&own) = material.get(i) else {
            return Ok(None);
        };
        let mut gone = Vec::new();
        for f in faces(&c, None)? {
            let solid_sides = face_side_regions(&c, f)?
                .iter()
                .flatten()
                .filter(|r| material.contains(r))
                .count();
            if solid_sides != 1 {
                return Ok(None);
            }
            if !borders(&c, f, &[own])? {
                gone.push(f);
            }
        }
        opened.retain(|f| !gone.contains(f));
        delete_faces(k, &mut c, &gone)?;
        // no face around the solid itself went, so its region stands; every other is empty now
        for r in regions(&c, None)? {
            c.region_mut(r)?.set_is_void(i32::from(r != own));
        }
        opened_in_all += opened.len();
        solids.push((c, opened));
    }
    Ok((opened_in_all == open.len()).then_some(solids))
}

/// Whether an inward wall of `wall` from the faces of the solid `b` but `open` fills it: the
/// room test ([`shell_wall_room`]) finds no point farther than the wall from all of them. A
/// point it found but could not prove counts as room, and a face it cannot measure too, so the
/// refusal of such a solid stands.
fn fills(k: &mut Kernel, b: &mut Brep, open: &[FaceId], wall: f64) -> Result<bool> {
    Ok(matches!(
        shell_wall_room(k, b, open, wall)?,
        WallRoom::NotShown {
            unproved: false,
            ..
        }
    ))
}

/// `b` shelled with a wall inward (`options.offset.distance` < 0) shell by shell
/// ([module](self)), `open` its faces left open. The material that stays is what lies within
/// the wall of a face that stays: the outer shell's solid shelled by itself, and round each
/// cavity a skin of the wall's thickness, as far as the outer solid reaches; the cavities stay
/// empty. A body of several solids, one of them with a cavity, is shelled so solid by solid
/// ([`solids_apart`]); a solid the wall fills ([`fills`]) stays as it is, unless it fills them
/// all: then the first one's refusal stands. `None` for a wall outward, a sheet's shell, a body without cavities or
/// with cavities this does not take ([`cavities`]), and an open face that is a cavity's wall:
/// those shell as before. With it, the walls the solids' own shells left thicker than asked.
///
/// # Errors
///
/// Those of the copies, the face deletion, the outer solid's shell ([`shell_brep_with_walls`]),
/// the cavities' offsets and the booleans.
pub fn shell_by_shell(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
) -> Result<Option<(Brep, Vec<ThickWall>)>> {
    let wall = -options.offset.distance;
    if wall <= 0.0 || !options.create_offset_solid {
        return Ok(None);
    }
    let parted = touching_cavities_apart(k, b)?;
    let b = parted.as_ref().unwrap_or(b);
    if !void_regions(b)?.is_empty() && material_regions(b)?.len() > 1 {
        let Some(solids) = solids_apart(k, b, open)? else {
            return Ok(None);
        };
        let mut made: Option<Brep> = None;
        let mut thicker = Vec::new();
        // the first refusal of a solid with no room for the wall
        let mut no_room = None;
        let mut hollowed = false;
        for (mut solid, open) in solids {
            let shelled = match shell_by_shell(k, &solid, options, &open) {
                Ok(None) => shell_brep_with_walls(k, &solid, options, &open).map(Some),
                r => r,
            };
            let (shelled, walls) = match shelled {
                Ok(Some(shelled)) => {
                    hollowed = true;
                    shelled
                }
                Ok(None) => return Ok(None),
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(e) if fills(k, &mut solid, &open, wall)? => {
                    no_room.get_or_insert(e);
                    (solid, Vec::new())
                }
                Err(e) => return Err(e),
            };
            thicker.extend(walls);
            made = Some(match made {
                Some(made) => boolean(k, made, shelled, BooleanOperation::Union)?.result,
                None => shelled,
            });
        }
        if let (false, Some(e)) = (hollowed, no_room) {
            return Err(e);
        }
        let Some(mut made) = made else {
            return Ok(None);
        };
        put_outer_shells_first(&mut made)?;
        return Ok(Some((made, thicker)));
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
        let (mut c, mut opened) = copy_with_open(k, b, open)?;
        let copied_voids = void_regions(&c)?;
        let mut gone = Vec::new();
        for f in faces(&c, None)? {
            if borders(&c, f, &copied_voids)? {
                gone.push(f);
            }
        }
        opened.retain(|f| !gone.contains(f));
        delete_faces(k, &mut c, &gone)?;
        all_material(&mut c)?;
        (c, opened)
    };
    if open_in_outer.len() != open.len() {
        return Ok(None);
    }
    let (mut made, walls) = shell_brep_with_walls(k, &outer, options, &open_in_outer)?;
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
    put_outer_shells_first(&mut made)?;
    Ok(Some((made, walls)))
}
