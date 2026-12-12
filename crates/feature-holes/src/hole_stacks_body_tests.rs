#![allow(clippy::unwrap_used, clippy::panic)]

use cad_values::Vec3;
use solidcraft_kernel::{BoolOp, boolean, box_solid, cylinder, transform_matrix};

use super::hole_stacks;

/// A hole of a body mirrored in SMLib is still a bore, where the mirror puts it: its wall's NURBS
/// form runs against its cylinder, and the shell's side is read as the cylinder's.
#[test]
fn a_mirrored_hole_is_still_a_bore() {
    let plate = box_solid(Vec3::ZERO, Vec3::new(30., 40., 20.)).unwrap();
    let hole = cylinder(Vec3::new(20., 20., -5.), Vec3::Z, 5.0, 30.0).unwrap();
    let holed = boolean(&plate, &hole, BoolOp::Cut).unwrap().unwrap();
    // The mirror in x = 0.
    let mirror = [[-1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];
    let mirrored = transform_matrix(&holed, mirror).unwrap();
    let o = crate::hole_stacks_data::Options { touching: 0.05, axis_tolerance: 0.1, slots: false, diameters: Vec::new() };
    for (what, body, x) in [("source", &holed, 20.0), ("mirrored", &mirrored, -20.0)] {
        let Ok(read) = hole_stacks(&[body.record()], &o) else { panic!("{what}: hole stacks refused") };
        assert_eq!(read.lone.len(), 1, "{what}: {:?}", read.lone);
        let h = &read.lone[0];
        assert!((h.at.x - x).abs() < 1e-6 && (h.at.y - 20.).abs() < 1e-6, "{what}: {h:?}");
        assert!((h.d - 10.).abs() < 1e-9 && (h.depth - 20.).abs() < 1e-6, "{what}: {h:?}");
        // From one face of the plate to the other, either way along z.
        let end = h.at.z + h.axis.z * h.depth;
        assert!(h.axis.z.abs() > 1. - 1e-9, "{what}: {h:?}");
        assert!([h.at.z, end].iter().all(|z| z.abs() < 1e-6 || (z - 20.).abs() < 1e-6) && (end - h.at.z).abs() > 19., "{what}: {h:?}");
    }
}
