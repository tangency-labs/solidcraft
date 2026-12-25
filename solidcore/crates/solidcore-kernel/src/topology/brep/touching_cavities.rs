//! A closed hollow that touches the space outside its solid at a point, given back the empty
//! region of its own (solidcraft#38713).
//!
//! Not upstream in SMLib. A boolean that makes a hollow whose corner is the corner of a pocket
//! keeps the hollow as a void region: a point lets nothing through. A record has one closed
//! boundary for the solid's one connected surface, so the body read back from it lists the
//! hollow's walls in the infinite region's shell, as walls of the outside
//! ([`crate::topology::brep_data`] has no other place for them). What works cavity by cavity
//! then sees none.
//!
//! [`touching_cavities_apart`] tells the two by the faces: those joined along edges bound one
//! part of the empty space, and a part whose faces' volume is proved negative
//! ([`faces_volume_sign`]) is a hollow, its volume taken off the solid's. Each goes to a void
//! region of its own, the regions as the boolean leaves them. The solid's own shell, the faces,
//! the edges and the shared vertex stay as they are.
//!
//! | Rust | Upstream |
//! |---|---|
//! | [`touching_cavities_apart`] | (not upstream) |
//!
//! Deviations: none (not upstream). Work: one walk of the edges per outside shell. For split
//! shells, one copy of the body and one certified volume sign per part, no recursion.

use std::collections::BTreeMap;

use crate::error::Result;
use crate::kernel::Kernel;
use crate::mass::enclosure::{faces_volume_sign, VolumeSign};
use crate::topology::brep::p1::edges;
use crate::topology::shell::{
    is_inner_shell_of, region_post_insert_shell, shell_move_faceuses, ShellType, SM_FALSE,
};
use crate::topology::{edge, Brep, FaceId, FaceuseId, Region, Shell, ShellId};

/// A copy of `b`, its ids kept, with every closed hollow that the infinite region's shells hold
/// in a void region of its own ([module](self)); `None` for a body without one, and for one
/// whose split shells do not each have exactly one proved outer part (as when two solids
/// touch at a point) and proved hollows for the rest, or where another solid lies inside an
/// extracted hollow.
///
/// # Errors
///
/// Those of the copy and the topology walk; a defect or cancellation of a volume's sign.
pub fn touching_cavities_apart(k: &mut Kernel, b: &Brep) -> Result<Option<Brep>> {
    let parts = outside_parts(b)?;
    if parts.is_empty() {
        return Ok(None);
    }
    let mut copy = b.clone_standing_for_self_keeping_definitions()?;
    let mut hollows = Vec::new();
    // Separate pieces have separate outside shells. Only a second outer part of the
    // same shell means that solids touch at a vertex (solidcraft#40061).
    for group in parts.chunk_by(|a, b| a.shell == b.shell) {
        let mut outer = 0_usize;
        for part in group {
            let faces: Vec<FaceId> = part.uses.iter().map(|&(f, _)| f).collect();
            match faces_volume_sign(k, &mut copy, &faces) {
                Ok(VolumeSign::Positive(_)) => outer += 1,
                Ok(VolumeSign::Negative(_)) => hollows.push(part),
                Err(e) if e.is_defect() || e.is_cancelled() => return Err(e),
                Ok(VolumeSign::Undecided(_)) | Err(_) => return Ok(None),
            }
        }
        if outer != 1 {
            return Ok(None);
        }
    }
    let mut extracted = Vec::with_capacity(hollows.len());
    for part in hollows {
        let region = copy.add_region_record(Region::new())?;
        copy.region_mut(region)?.set_is_void(1);
        copy.post_insert_region(region)?;
        let shell = copy.add_shell_record(Shell::default())?;
        copy.shell_mut(shell)?
            .set_shell_type(ShellType::Faceuse.code());
        region_post_insert_shell(&mut copy, region, shell)?;
        let uses: Vec<FaceuseId> = part.uses.iter().map(|&(_, fu)| fu).collect();
        shell_move_faceuses(&mut copy, part.shell, shell, &uses)?;
        extracted.push((part.shell, shell));
    }
    copy.refresh_cached_topology();
    // If another separate solid lies inside an extracted hollow, record round-tripping
    // left that solid's outside shell in the infinite region instead of the hollow's void.
    // Decline the split so callers keep their nested-solid fallback instead of treating
    // the hollow as an empty void and erasing the enclosed piece.
    if let Some(outside) = copy.infinite_region() {
        let remaining = copy.region(outside)?.shells.clone();
        if remaining.len() > 1 {
            for &(owner_shell, hollow_shell) in &extracted {
                for &other in &remaining {
                    if other == owner_shell {
                        continue;
                    }
                    match is_inner_shell_of(k, &mut copy, other, Some(hollow_shell)) {
                        Ok(SM_FALSE) => {}
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Ok(_) | Err(_) => return Ok(None),
                    }
                }
            }
        }
    }
    Ok(Some(copy))
}

/// Faces of one shell of the infinite region that edges join, with their uses in that shell.
struct Part {
    shell: ShellId,
    uses: Vec<(FaceId, FaceuseId)>,
}

/// The parts of each split outside shell, grouped by shell in face-use order. A face
/// with both its uses in the shell (a sheet's) makes the body none of this reads: no parts.
fn outside_parts(b: &Brep) -> Result<Vec<Part>> {
    let Some(outside) = b.infinite_region() else {
        return Ok(Vec::new());
    };
    let mut parts = Vec::new();
    for &shell in &b.region(outside)?.shells {
        let mut use_of = BTreeMap::new();
        let mut order = Vec::new();
        for fu in b.shell(shell)?.get_faceuses()? {
            let Some(f) = b.faceuse(fu)?.face else {
                continue;
            };
            if use_of.insert(f, fu).is_some() {
                return Ok(Vec::new());
            }
            order.push(f);
        }
        // each face's part, named by its lowest face (union-find over the edges)
        let mut root: BTreeMap<FaceId, FaceId> = order.iter().map(|&f| (f, f)).collect();
        for e in edges(b, None)? {
            let mut first = None;
            for f in edge::faces(b, e, None)? {
                if !use_of.contains_key(&f) {
                    continue;
                }
                let r = find(&mut root, f);
                let to = first.map_or(r, |to| r.min(to));
                root.insert(r, to);
                if let Some(first) = first {
                    root.insert(first, to);
                }
                first = Some(to);
            }
        }
        let mut at: BTreeMap<FaceId, Vec<(FaceId, FaceuseId)>> = BTreeMap::new();
        for f in order {
            if let Some(&fu) = use_of.get(&f) {
                at.entry(find(&mut root, f)).or_default().push((f, fu));
            }
        }
        if at.len() > 1 {
            parts.extend(at.into_values().map(|uses| Part { shell, uses }));
        }
    }
    Ok(parts)
}

/// The face that names `f`'s part. Every face on the way is then named by it directly, so the
/// walks of a large body stay short.
fn find(root: &mut BTreeMap<FaceId, FaceId>, f: FaceId) -> FaceId {
    let mut top = f;
    while let Some(&up) = root.get(&top).filter(|&&up| up != top) {
        top = up;
    }
    let mut at = f;
    while let Some(up) = root.insert(at, top).filter(|&up| up != top && up != at) {
        at = up;
    }
    top
}
