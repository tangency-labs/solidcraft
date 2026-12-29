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
        let Ok(read) = hole_stacks(&[body], &o) else { panic!("{what}: hole stacks refused") };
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

/// A hole's entry on a face that keeps its offset rises as on the same face held as its net alone
/// (tangency-labs/solidcraft#32919). An arched sheet, z = 24 t (1 - t) over x = 30 t, thickened by
/// 2 keeps its far face so. A hole along z entering it 2 off the arch at t = 1/4, where the arch
/// climbs 0.4 for 1 along, finds the face at most about 2 x 0.4 = 0.8 higher within 2 of its axis:
/// less over the arch, which bends away, more under it.
#[test]
fn the_entry_rise_on_a_kept_offset_is_its_nets() {
    use cad_values::{MAX_BEZIER_CTRL, Plane, Seg2, Vec2};
    let mut p = [Vec2::ZERO; MAX_BEZIER_CTRL];
    for (at, (x, y)) in p.iter_mut().zip([(0., 0.), (10., 8.), (20., 8.), (30., 0.)]) {
        *at = Vec2::new(x, y);
    }
    let upright = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let sheet = solidcraft_kernel::extrude_sheet(&upright, &[vec![Seg2::Bezier { n: 3, p }]], 0., 30.).unwrap();
    let kept = solidcraft_kernel::thicken(&sheet, 2.0, false).unwrap();
    let face = kept.record().faces.iter().position(|f| f.keeps_offset()).expect("the far face keeps its offset");
    let mut record = kept.record().clone();
    let net = record.faces[face].nurbs.take().unwrap().into_inner();
    record.faces[face].surface = net;
    let plain = solidcraft_kernel::Body::from_record(record).unwrap();

    let off = 2.0 / 1.16f64.sqrt();
    let (at, way) = [1.0, -1.0]
        .map(|way| (Vec3::new(7.5 - 0.4 * off * way, -15., 4.5 + off * way), way))
        .into_iter()
        .find(|(at, _)| matches!(kept.point_lies_on_face(face, *at, 1e-3), Ok(Some(_))))
        .expect("the face is 2 off the arch on one side");
    let rise = |body| crate::entry_rise_body::body_entry_rise(body, at, Vec3::new(0., 0., way), 2.0, 1e-3);
    let (now, was) = (rise(&kept), rise(&plain));
    assert!((now - was).abs() < 1e-9, "{now} on the kept offset, {was} on its net");
    assert!(if way > 0. { (0.5..0.8).contains(&was) } else { (0.8..1.2).contains(&was) }, "{was}, {way}");
}
