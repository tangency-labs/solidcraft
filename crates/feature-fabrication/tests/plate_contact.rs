//! Plate contact through ops on fixture F of the Tab and Slot design: `Bottom`
//! (0,0,0)–(160,100,6) and `Wall` (20,30,6)–(140,36,66), P Bottom's top (z = 6, n = +z).
#![allow(clippy::unwrap_used)]

use cad_values::Vec3;
use solidcraft_feature_fabrication::ops::plate_contact::{Contact, PairSkip, Plane, PlateBody as _};
use solidcraft_kernel::{Body, KernelError};

/// The box of side lengths `size` from `origin`.
fn make_box(origin: [f64; 3], size: [f64; 3]) -> Result<Body, KernelError> {
    solidcraft_kernel::box_solid(Vec3::from(origin), Vec3::new(origin[0] + size[0], origin[1] + size[1], origin[2] + size[2]))
}

/// A body's face, edge and vertex counts.
fn counts(b: &Body) -> [usize; 3] {
    [b.face_count(), b.edge_count(), b.vertex_count()]
}

const TOL: f64 = 1.0e-3;

fn plane(at: [f64; 3], n: Vec3) -> Plane {
    Plane::through(Vec3::new(at[0], at[1], at[2]), n).unwrap()
}

/// Wall on Bottom: a touch, Wall's y pair, 6 thick; neither body changes.
#[test]
fn wall_on_bottom_is_a_joint() {
    let bottom = make_box([0.0, 0.0, 0.0], [160.0, 100.0, 6.0]).unwrap();
    let wall = make_box([20.0, 30.0, 6.0], [120.0, 6.0, 60.0]).unwrap();
    let p = plane([0.0, 0.0, 6.0], Vec3::Z);
    let got = wall.plate_pair(&bottom, p, TOL).unwrap().unwrap();
    assert_eq!(got.contact, Contact::Touch { delta: 0.0 });
    assert!((got.faces.thickness - 6.0).abs() < 1e-9, "{got:?}");
    assert_eq!(counts(&wall), [6, 12, 8]);
    assert_eq!(counts(&bottom), [6, 12, 8]);
    assert!(wall.plate_pair(&bottom, p, 0.0).is_err());
}

/// Bottom as the tab plate on Wall's foot (z = 6, n = −z): Bottom lies face to face on the
/// plane's side, no pair; the reverse (Wall on Bottom's top) is a joint: swapped.
#[test]
fn bottom_under_wall_is_swapped() {
    let bottom = make_box([0.0, 0.0, 0.0], [160.0, 100.0, 6.0]).unwrap();
    let wall = make_box([20.0, 30.0, 6.0], [120.0, 6.0, 60.0]).unwrap();
    let foot = plane([0.0, 0.0, 6.0], -Vec3::Z);
    let top = plane([0.0, 0.0, 6.0], Vec3::Z);
    let forward = bottom.plate_pair(&wall, foot, TOL).unwrap();
    assert!(forward.is_err(), "{forward:?}");
    assert_eq!(bottom.plate_pair_swapped(&wall, foot, top, TOL).unwrap(), Err(PairSkip::Swapped));
}
