//! (not in the fork, solidcraft#33728) A face move on a body of several lumps: the lumps the
//! move does not touch are taken apart first and joined back after.
//!
//! A body's lumps are separate solids, kept in one body (a union of two solids apart keeps
//! both). A face move (a draft, a face offset) edits the lump whose faces it moves; the local
//! operation knows nothing of the other lumps, so where the moved faces come to meet or reach
//! into another lump (a side drafted out under a boss that floated over its rim), the body came
//! out as two lumps overlapping or touching, which is no regular solid. The part as modelled is
//! the move made on its own lump and that lump joined with the others: the other lumps are
//! taken out of the body before the move and united with it after.
//!
//! A lump is a material region: the faces that bound it, its cavities' walls among them. No
//! recursion.

use crate::error::{EntityRef, Result};
use crate::kernel::Kernel;
use crate::topology::brep::p1::{faces as brep_faces, regions};
use crate::topology::brep::p3::{
    brep_copy_mapped, delete_face, with_kernel_callbacks, DeleteFaceOptions,
};
use crate::topology::face::p2::face_side_regions;
use crate::topology::topology_traverser::Marks;
use crate::topology::{Brep, FaceId, RegionId};

/// The lump of each face of `faces`: the material region it bounds (`None` for a face with
/// material on neither side, or on both). A lump's cavities' walls bound its region too, so a
/// hollow solid is one lump.
fn lumps_of(b: &Brep, faces: &[FaceId]) -> Result<Vec<Option<RegionId>>> {
    let mut out = Vec::new();
    for &f in faces {
        let mut material = None;
        let mut count = 0usize;
        for r in face_side_regions(b, f)?.into_iter().flatten() {
            if b.region(r)?.is_void() == 0 {
                material = Some(r);
                count += 1;
            }
        }
        out.push(if count == 1 { material } else { None });
    }
    Ok(out)
}

/// Deletes the faces `gone` of `b` with their edges and vertices; the regions on a deleted
/// face's two sides become one, and the infinite region is empty space again.
fn delete_faces(k: &mut Kernel, b: &mut Brep, gone: &[FaceId]) -> Result<()> {
    let editing = b.editing_enabled();
    b.set_editing_enabled(true);
    let r = with_kernel_callbacks(k, b, |k, b, env| {
        let mut marks = Marks::default();
        for &f in gone {
            delete_face(
                k,
                b,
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
    });
    b.set_editing_enabled(editing);
    r?;
    b.refresh_cached_topology();
    let infinite = b.infinite_region();
    for r in regions(b, None)? {
        if Some(r) == infinite {
            b.region_mut(r)?.set_is_void(1);
        }
    }
    Ok(())
}

/// The lumps of `b` holding no face of `moved`, taken out of `b` ([module](self)) and given back
/// as a body of their own; `None`, `b` left as it is, for a body of one lump or one whose every
/// lump holds a moved face. `b` keeps its own ids for the faces left in it.
///
/// # Errors
///
/// Those of the topology walk, the copy and the face deletion.
pub fn other_lumps_apart(k: &mut Kernel, b: &mut Brep, moved: &[FaceId]) -> Result<Option<Brep>> {
    let faces = brep_faces(b, None)?;
    let lump = lumps_of(b, &faces)?;
    // a face with material on neither side or both: no lumps to tell apart
    if lump.iter().any(Option::is_none) {
        return Ok(None);
    }
    let mut touched = Vec::new();
    for (&f, &l) in faces.iter().zip(&lump) {
        if moved.contains(&f) && !touched.contains(&l) {
            touched.push(l);
        }
    }
    if touched.is_empty() || lump.iter().all(|l| touched.contains(l)) {
        return Ok(None);
    }
    let mut in_touched = Vec::new();
    let mut apart = Vec::new();
    for (&f, l) in faces.iter().zip(&lump) {
        if touched.contains(l) {
            in_touched.push(f);
        } else {
            apart.push(f);
        }
    }
    // the other lumps, from a copy with every face of a touched lump deleted
    let (mut rest, map) = brep_copy_mapped(k, b)?;
    let mut gone_in_rest = Vec::new();
    for &f in &in_touched {
        // (a face the copy names no copy of has no entry: the lumps are left together)
        let Ok(Some(EntityRef::Face(copy))) = map.get_at(Some(EntityRef::Face(f))) else {
            return Ok(None);
        };
        gone_in_rest.push(copy);
    }
    delete_faces(k, &mut rest, &gone_in_rest)?;
    // the body keeps the touched lumps
    delete_faces(k, b, &apart)?;
    Ok(Some(rest))
}
