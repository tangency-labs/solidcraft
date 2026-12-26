//! A record's cavities read as cavities: a material region's inner shell whose faces have
//! their two sides swapped is turned the right way round.
//!
//! Not upstream in SMLib. A record names, for each face use, the face and the side of it the
//! use's shell takes (its orientation), and `SmBrep::MakeTopologyFromData` puts each use in its
//! shell as named. A material region's inner shells bound the voids inside it, so each one's
//! part of the region's volume (its faces' flux, each face counted from its material side as
//! every volume and its sign are, [`crate::mass::enclosure`]) has the sign opposite to its outer
//! shell's: the void's volume taken off. A record whose void's shell has its faces' sides
//! swapped (each face's normal points into the material, while the material's use of it says it
//! points into the void) counts the void as material instead, adding its volume where it should
//! take it off.
//!
//! [`orient_cavity_shells`] decides each part by the certified sign of its faces' volume
//! ([`faces_volume_sign`]). Where an inner shell's sign is proved equal to its region's outer
//! shell's, it swaps each of the inner shell's faces' two uses between the shell and the shell
//! on the face's other side ([`swap_reflection_shells`], as a mirror turns a whole body round):
//! every use keeps its face, loops, edge uses and orientation and changes only its shell, so
//! the face's material side becomes the use that faces the material. The geometry and the edge
//! uses' radial order stay as read: they were right, only the sides were named the wrong way
//! round. The cached face lists are then refreshed ([`Brep::refresh_cached_topology`]). The
//! signs are decided on the body and it is then put back exactly ([`Brep::with_rollback`]):
//! a sign makes the pcurves it reads where they are missing, and those may raise an edge's
//! tolerance, which a read does not record; the shells' face uses are all that changes.
//!
//! A region's outer shell is the one mated to the region enclosing it ([`outer_shells`]),
//! whatever the list order; a region with none found is left as read. The comparison with the
//! outer shell, not a fixed sign, keeps a body that is wholly inside out (every part's sign
//! negated) as read, as consistent as it came. The infinite region and void regions are not
//! turned (their shells are their material neighbours' other sides). A sign left undecided, or
//! one the enclosure cannot read (a surface with no NURBS form, a shell that is not closed, a
//! face with material or void on both sides), and an inner shell with a face whose other side
//! is not a face-use shell, leave the shell as read: only proved signs turn one.
//!
//! | Rust | Upstream |
//! |---|---|
//! | [`orient_cavity_shells`] | (not upstream) |
//!
//! Deviations: none (not upstream). Work: nothing for a body with no material region of two
//! shells or more; else one snapshot of the body and one certified volume sign per shell of
//! such a region, no recursion.

use crate::error::Result;
use crate::kernel::Kernel;
use crate::mass::enclosure::{faces_volume_sign, VolumeSign};
use crate::topology::brep::outer_shells::outer_shells;
use crate::topology::brep::p1::{regions, swap_reflection_shells};
use crate::topology::{Brep, FaceId, RegionId, ShellId};

/// Turns the right way round every inner shell of a material region of `b` whose faces'
/// volume is proved to have the sign of the region's outer shell's (module doc): each of its
/// faces' uses moves to the shell on the face's other side and that side's use to it.
///
/// # Errors
///
/// Those of [`Brep::snapshot`], [`outer_shells`] and [`swap_reflection_shells`]; a defect or
/// cancellation of a volume's sign ([`faces_volume_sign`]).
pub fn orient_cavity_shells(k: &Kernel, b: &mut Brep) -> Result<()> {
    let mut material = Vec::new();
    for r in regions(b, None)? {
        let region = b.region(r)?;
        if Some(r) != b.infinite_region() && region.is_void() == 0 && region.shells.len() > 1 {
            material.push(r);
        }
    }
    if material.is_empty() {
        return Ok(());
    }
    // decided on the body and then put back exactly (the signs make missing pcurves and
    // may raise tolerances): the read body changes only in its shells' face uses
    let turn = b.with_rollback(|probe| shells_to_turn(k, probe, &material), |_| false)?;
    for &s in &turn {
        for f in shell_faces(b, s)? {
            swap_reflection_shells(b, f)?;
        }
    }
    if !turn.is_empty() {
        b.refresh_cached_topology();
    }
    Ok(())
}

/// The inner shells of `b`'s regions `material` (material regions of two shells or more)
/// whose faces' volume is proved to have the sign of their region's outer shell's, each with
/// every face's other side a face-use shell.
fn shells_to_turn(k: &Kernel, b: &mut Brep, material: &[RegionId]) -> Result<Vec<ShellId>> {
    let mut turn = Vec::new();
    let outer = outer_shells(b)?;
    for &r in material {
        let Some(&o) = outer.get(&r) else {
            continue;
        };
        let inner = inner_shells(b, r, o)?;
        if inner.is_empty() {
            continue;
        }
        let Some(outward) = proved_sign(k, b, &shell_faces(b, o)?)? else {
            continue;
        };
        for s in inner {
            if !mates_in_face_shells(b, s)? {
                continue;
            }
            if proved_sign(k, b, &shell_faces(b, s)?)? == Some(outward) {
                turn.push(s);
            }
        }
    }
    Ok(turn)
}

/// Region `r`'s face-use shells other than its outer shell `o`.
fn inner_shells(b: &Brep, r: RegionId, o: ShellId) -> Result<Vec<ShellId>> {
    let mut inner = Vec::new();
    for &s in &b.region(r)?.shells {
        if s != o && b.shell(s)?.is_faceuse_shell() {
            inner.push(s);
        }
    }
    Ok(inner)
}

/// Shell `s`'s faces, from its face uses (the cached face lists are refreshed only at the end).
fn shell_faces(b: &Brep, s: ShellId) -> Result<Vec<FaceId>> {
    let mut faces = Vec::new();
    for fu in b.shell(s)?.get_faceuses()? {
        faces.extend(b.faceuse(fu)?.face);
    }
    Ok(faces)
}

/// Whether every face use of shell `s` has a mate in a face-use shell, so that each of its
/// faces' two uses can trade shells.
fn mates_in_face_shells(b: &Brep, s: ShellId) -> Result<bool> {
    for fu in b.shell(s)?.get_faceuses()? {
        let Some(mate) = b.faceuse(fu)?.mate else {
            return Ok(false);
        };
        let Some(other) = b.faceuse(mate)?.shell else {
            return Ok(false);
        };
        if !b.shell(other)?.is_faceuse_shell() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The proved sign of `faces`' volume (`true`: positive); `None` when it is undecided or the
/// enclosure cannot read them.
fn proved_sign(k: &Kernel, b: &mut Brep, faces: &[FaceId]) -> Result<Option<bool>> {
    match faces_volume_sign(k, b, faces) {
        Ok(VolumeSign::Positive(_)) => Ok(Some(true)),
        Ok(VolumeSign::Negative(_)) => Ok(Some(false)),
        Err(e) if e.is_defect() || e.is_cancelled() => Err(e),
        Ok(VolumeSign::Undecided(_)) | Err(_) => Ok(None),
    }
}
