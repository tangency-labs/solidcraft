use super::*;
use solidcraft_kernel::api::record::brep::{OrientedFace, Region};

/// A record of no faces and no edges.
fn empty() -> Brep {
    Brep { version: 1, tolerance: 1e-6, regions: Vec::new(), shells: Vec::new(), faces: Vec::new(), edges: Vec::new(), vertices: Vec::new() }
}

/// A record of one hole wall: a cylinder of radius 1 whose axis runs along +x from 0 to 10, its
/// material outside it, bare of edges and loops.
fn horizontal_hole() -> Brep {
    let frame = Frame { origin: [0.0, 0.0, 0.0], x_axis: [0.0, 1.0, 0.0], y_axis: [0.0, 0.0, 1.0] };
    let wall = Face {
        surface: Surface::Cylinder { frame, radius: 1.0 },
        nurbs: None,
        domain: [[0.0, std::f64::consts::TAU], [0.0, 10.0]],
        loops: Vec::new(),
    };
    let mut record = empty();
    record.faces.push(wall);
    record.regions.push(Region { shells: Vec::new(), void: false });
    record.shells.push(Shell::Faces { faces: vec![OrientedFace { face: 0, forward: false }], wires: Vec::new() });
    record
}

#[test]
fn a_direction_with_no_length_is_refused() {
    let record = empty();
    assert!(print_bridges(&record, [0.0, 0.0, 0.0]).is_err());
    assert!(print_bridges(&record, [f64::NAN, 0.0, 1.0]).is_err());
    assert!(print_bridges(&record, [0.0, 0.0, 1.0]).is_ok_and(|f| f.is_empty()));
}

#[test]
fn the_round_roof_of_a_horizontal_hole_gets_a_strip_where_the_wall_turns_45_degrees() {
    let record = horizontal_hole();
    let found = print_bridges(&record, [0.0, 0.0, 3.0]).unwrap_or_default();
    assert_eq!(found.len(), 1, "{found:?}");
    let f = &found[0];
    let level = std::f64::consts::FRAC_1_SQRT_2;
    assert_eq!((f.kind, f.face, f.wall), (Kind::Roof, 0, 0));
    assert!((f.plane.origin.z - level).abs() < 1e-9 && (f.plane.origin.x - 5.0).abs() < 1e-9, "{:?}", f.plane);
    assert!(f.room.is_some_and(|r| (r - (1.0 - level)).abs() < 1e-9), "{:?}", f.room);
    // The strip is the wall's length by the chord there.
    let xs: Vec<f64> = f.profile.outer.segs.iter().filter_map(|s| if let Seg2::Line { a, .. } = s { Some(a.x.abs()) } else { None }).collect();
    assert!(xs.len() == 4 && xs.iter().all(|x| (x - 5.0).abs() < 1e-9), "{xs:?}");
    // A hole running along the print direction has no roof.
    assert!(print_bridges(&record, [1.0, 0.0, 0.0]).unwrap_or_default().is_empty());
}
