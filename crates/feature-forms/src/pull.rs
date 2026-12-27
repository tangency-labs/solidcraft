//! Pull: Form points land on a target body at an offset, and the offset is proved over the whole
//! evaluated Form. The landing, the proof and the raise search are the kernel's
//! (`solidcore-forms`: `form_cage::pull`, `form_clearance`); here is which controls move with a
//! pulled point.
use super::symmetry::Symmetry;
use super::{Cage, Result};
use cad_values::Vec3;
use std::collections::BTreeMap;

pub use solidcraft_kernel::form_services::form_cage::pull::{
    Aim, Landing, MAX_OFFSET, Probe, Side, Start, crosses_target, first_guess, land, largest_move, lever, line_probes, line_start, point_normals,
    raise_ways, raised, sheet_line_start, side_probe, signed_distance, way_between,
};
pub use solidcraft_kernel::form_services::form_clearance::{Answer, Clearance, FormCage, MAX_LOOKS, Raises, Want, Why};

/// Where an edit that sends `vertex` to `to` (in the Form's frame) puts it and the points that
/// follow it: its symmetry partners, as [`Symmetry::constrain`] places them, so whatever symmetry
/// the Form keeps. Without symmetry the point alone. The points told are the group `vertex` moves
/// with; a point on the mirror plane is told once, where the plane leaves it.
pub fn partner_targets(cage: &Cage, symmetry: Option<&Symmetry>, vertex: usize, to: Vec3) -> Result<BTreeMap<usize, Vec3>> {
    let mut targets = solidcraft_geom::btree_map_from([(vertex, to)]);
    if let Some(symmetry) = symmetry {
        symmetry.constrain(cage, &mut targets)?;
    }
    Ok(targets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_takes_its_mirror_partner_along_and_stays_on_the_plane() {
        let cage = super::super::primitives::Parameters::default().build().unwrap();
        let symmetry = Symmetry::new(&cage, 0).unwrap();
        let off = cage.points.iter().position(|p| p.x > 1.0).unwrap();
        let partner = symmetry.partners[off];
        assert_ne!(off, partner);
        // Without symmetry the point alone, where it was sent.
        let to = Vec3::new(2.0, 3.0, 4.0);
        assert_eq!(partner_targets(&cage, None, off, to).unwrap(), BTreeMap::from([(off, to)]));
        // With the YZ mirror its partner goes to the mirror image: x turns its sign.
        let both = partner_targets(&cage, Some(&symmetry), off, to).unwrap();
        assert_eq!(both, BTreeMap::from([(off, to), (partner, Vec3::new(-2.0, 3.0, 4.0))]));
        // A point on the plane is its own partner and keeps x = 0.
        let on = cage.points.iter().position(|p| p.x == 0.0).unwrap();
        assert_eq!(partner_targets(&cage, Some(&symmetry), on, to).unwrap(), BTreeMap::from([(on, Vec3::new(0.0, 3.0, 4.0))]));
        // A point the cage does not have is refused.
        assert!(partner_targets(&cage, Some(&symmetry), cage.points.len(), to).is_err());
    }
}
