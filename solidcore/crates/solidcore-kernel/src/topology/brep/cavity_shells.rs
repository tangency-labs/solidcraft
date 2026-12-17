//! A record's cavities read as cavities: a material region's inner shell whose faces have
//! their two sides swapped is turned the right way round.
//!
//! Not upstream in SMLib. A record names, for each face use, the face and the side of it the
//! use's shell takes (its orientation), and `SmBrep::MakeTopologyFromData` puts each use in its
//! shell as named. A material region's inner shells bound the voids inside it, so each one's
//! part of the region's volume (its faces' flux, each face counted from its material side as
//! every volume and its sign are, [`crate::mass::enclosure`]) is negative: the void's volume
//! taken off. A record whose void's shell has its faces' sides swapped (each face's normal
//! points into the material, while the material's use of it says it points into the void)
//! counts the void as material instead, adding its volume where it should take it off.
//!
//! [`orient_cavity_shells`] decides each inner shell's part by the certified sign of its
//! faces' volume ([`faces_volume_sign`]) and, where that is proved positive, swaps each of its
//! faces' two uses between the shell and the shell on the face's other side
//! ([`swap_reflection_shells`], as a mirror turns a whole body round): every use keeps its
//! face, loops, edge uses and orientation and changes only its shell, so the face's material
//! side becomes the use that faces the material. The geometry and the edge uses' radial order
//! stay as read: they were right, only the sides were named the wrong way round. The
//! cached face lists are then refreshed ([`Brep::refresh_cached_topology`]). A region's outer shell is the one
//! mated to the region enclosing it ([`outer_shells`]), whatever the list order; the infinite
//! region and void regions are not turned (their shells are their material neighbours' other
//! sides). A sign left undecided, or one the enclosure cannot read (a surface with no NURBS
//! form, a shell that is not closed, a face with material or void on both sides), leaves the
//! shell as read: only a proved sign turns one.
//!
//! | Rust | Upstream |
//! |---|---|
//! | [`orient_cavity_shells`] | (not upstream) |
//!
//! Deviations: none (not upstream). Work: one certified volume sign per inner shell of a
//! material region, no recursion.

use crate::error::Result;
use crate::kernel::Kernel;
use crate::mass::enclosure::{faces_volume_sign, VolumeSign};
use crate::topology::brep::outer_shells::outer_shells;
use crate::topology::brep::p1::{regions, swap_reflection_shells};
use crate::topology::Brep;

/// Turns the right way round every inner shell of a material region of `b` whose faces'
/// volume is proved positive (module doc): each of its faces' uses moves to the shell on the
/// face's other side and that side's use to it.
///
/// # Errors
///
/// Those of [`outer_shells`] and [`swap_reflection_shells`]; a defect or cancellation of the
/// volume's sign ([`faces_volume_sign`]).
pub fn orient_cavity_shells(k: &Kernel, b: &mut Brep) -> Result<()> {
    let outer = outer_shells(b)?;
    let mut turned = false;
    for r in regions(b, None)? {
        if Some(r) == b.infinite_region() || b.region(r)?.is_void() != 0 {
            continue;
        }
        for s in b.region(r)?.shells.clone() {
            if outer.get(&r) == Some(&s) || !b.shell(s)?.is_faceuse_shell() {
                continue;
            }
            // (from its face uses: the cached face lists are refreshed only at the end)
            let mut faces = Vec::new();
            for fu in b.shell(s)?.get_faceuses()? {
                faces.extend(b.faceuse(fu)?.face);
            }
            match faces_volume_sign(k, b, &faces) {
                Ok(VolumeSign::Positive(_)) => {
                    for &f in &faces {
                        swap_reflection_shells(b, f)?;
                    }
                    turned = true;
                }
                Err(e) if e.is_defect() || e.is_cancelled() => return Err(e),
                // a void's part, an undecided sign, or a shell the enclosure cannot read (no
                // proved sign): the shell stays as read
                Ok(VolumeSign::Negative(_) | VolumeSign::Undecided(_)) | Err(_) => {}
            }
        }
    }
    if turned {
        b.refresh_cached_topology();
    }
    Ok(())
}
