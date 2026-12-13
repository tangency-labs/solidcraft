#![allow(clippy::unwrap_used, clippy::panic)]

use cad_values::Vec3;
use solidcraft_kernel::{BoolOp, boolean, box_solid, cylinder, transform_matrix};

use super::hole_stacks;

/// #11615: the entry rise of a hole tilted along (3, 0, 4) / 5 on the top of a plate with twelve bores
/// looks only at the faces whose boxes hold the position, here the top face, and
/// still finds that face's rise, reach x 0.6 / 0.8. The old loop looked at every face.
#[test]
fn the_entry_rise_looks_only_at_faces_whose_boxes_hold_the_position() {
    let mut plate = box_solid(Vec3::ZERO, Vec3::new(80., 60., 10.)).unwrap();
    for i in 0..4 {
        for j in 0..3 {
            let bore = cylinder(Vec3::new(10. + 20. * f64::from(i), 10. + 20. * f64::from(j), -5.), Vec3::Z, 3.0, 20.0).unwrap();
            plate = boolean(&plate, &bore, BoolOp::Cut).unwrap().unwrap();
        }
    }
    let (s, c) = (0.6, 0.8);
    let at = Vec3::new(20., 30., 10.);
    let reach = 2.0;
    crate::entry_rise_body::FACES_LOOKED_AT.with(|n| n.set(0));
    let rise = crate::entry_rise_body::body_entry_rise(&plate, at, Vec3::new(s, 0., c), reach, 1e-6);
    let looked = crate::entry_rise_body::FACES_LOOKED_AT.with(core::cell::Cell::get);
    let faces = plate.face_count();
    assert!(faces >= 18, "{faces} faces");
    assert!((rise - reach * s / c).abs() < 1e-9, "rise {rise}, expected {}", reach * s / c);
    assert!(looked <= 3, "{looked} of {faces} faces looked at");
}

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
