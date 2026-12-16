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

use crate::boolean::api_brep::boolean;
use crate::geom::a_object::BooleanOperation;
use crate::kernel::Kernel;
use crate::topology::brep::p1::{faces, regions};
use crate::topology::brep::p3::{brep_copy, delete_face, with_kernel_callbacks, DeleteFaceOptions};
use crate::topology::face::p2::face_side_regions;
use crate::topology::topology_traverser::Marks;
use crate::topology::{Brep, FaceId, RegionId};
use crate::Result;

use super::p2::{offset_brep_simple, OffsetOptions, ShellOptions};
use crate::error::EntityRef;
use crate::offset::thin_features::shell_brep;
use crate::offset::wall_room::{shell_wall_room, WallRoom};
use crate::topology::brep::p3::brep_copy_mapped;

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

/// `b` shelled shell by shell ([module](self)), `open` its faces left open. The material that
/// stays is what lies within the wall of a face that stays, on the wall's side of it.
///
/// With a wall inward (`options.offset.distance` < 0): the outer shell's solid shelled by
/// itself, and round each cavity a skin of the wall's thickness, as far as the outer solid
/// reaches; the cavities stay empty.
///
/// With a wall outward (> 0): the outer shell's solid shelled outward by itself, and inside each
/// cavity a skin of the wall's thickness, the cavity less itself offset inward by the wall (all
/// of it when it closes up). A cavity's faces bound the material from inside it, so their wall
/// stands in the cavity, which lies within the body the outward shell leaves empty: the skins
/// stand apart from the outer wall and from each other, lumps of their own; a cavity the room
/// test cannot measure leaves the body to the executive. The executive's
/// offset of every face at once kept the cavity's walls offset into it but not the cavity's
/// faces, and the cavity came back full of material (solidcraft#33622).
///
/// `None` for a sheet's shell, a body without cavities or with cavities this does not take
/// ([`cavities`]), and an open face that is a cavity's wall: those shell as before.
///
/// # Errors
///
/// Those of the copies, the face deletion, the outer solid's shell ([`shell_brep`]), the
/// cavities' offsets and the booleans.
pub fn shell_by_shell(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
) -> Result<Option<Brep>> {
    let wall = -options.offset.distance;
    if wall == 0.0 || wall.is_nan() || !options.create_offset_solid {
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
    if wall < 0.0 {
        for i in 0..voids.len() {
            let Some(skin) = cavity_skin(k, b, i, -wall, options.offset)? else {
                return Ok(None);
            };
            if !faces(&skin, None)?.is_empty() {
                made = boolean(k, made, skin, BooleanOperation::Union)?.result;
            }
        }
        return Ok(Some(made));
    }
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

/// The skin of an outward wall `wall` (> 0) inside cavity `i` of `b` ([`void_regions`]'s
/// order): the cavity as a solid less that solid offset inward by `wall`, or the whole cavity
/// where the kernel's room test ([`shell_wall_room`]) shows no point of it deeper than the
/// wall, so the inward offset leaves nothing; `None` for a cavity the room test cannot measure.
///
/// # Errors
///
/// Those of the copies, the face deletion, the room test, the offset and the difference.
fn cavity_skin(
    k: &mut Kernel,
    b: &Brep,
    i: usize,
    wall: f64,
    offset: OffsetOptions,
) -> Result<Option<Brep>> {
    // the cavity as a solid: every face but its walls deleted
    let mut cavity = without_faces(k, b, |c, voids, f| {
        Ok(!borders(c, f, voids.get(i..=i).unwrap_or_default())?)
    })?;
    match shell_wall_room(k, &mut cavity, &[], wall)? {
        WallRoom::Room { .. } => {}
        WallRoom::NotShown { .. } | WallRoom::NoWalls => return Ok(Some(cavity)),
        WallRoom::Unmeasurable { .. } => return Ok(None),
    }
    // (inward: the cavity's own offset, against its faces' normals)
    let shrunk = offset_brep_simple(
        k,
        &mut cavity,
        OffsetOptions {
            distance: -wall,
            ..offset
        },
    )?;
    if faces(&shrunk, None)?.is_empty() {
        return Ok(Some(cavity));
    }
    Ok(Some(
        boolean(k, cavity, shrunk, BooleanOperation::Difference)?.result,
    ))
}
