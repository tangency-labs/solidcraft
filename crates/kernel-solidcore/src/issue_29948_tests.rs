//! #29948: a cylinder of radius 20 m and height 30 m, its top rim chamfered 3000 mm across the
//! top face and 4000 mm down the side, shelled with 2000 mm walls open at the bottom.

use solidcore_record::Vec3;

use crate::{ChamferSide, chamfer_sides_carrying_face, cylinder, measure, shell};

/// The shell builds, with the volume the walls have. Before, on Windows x64 builds, it was
/// refused ("Vec3::unitize: zero-length vector"): the offset of the top rim's closed edge
/// took, as its second end, the first end again a parameter rounding along the offset
/// intersection curve, and the edge kept a sliver of that curve, 1.7e-12 long, with no tangent.
///
/// The solid is the cylinder less its chamfered ring, a right triangle with legs 3000 across
/// and 4000 down, whose centroid is 20000 − 3000/3 = 19000 from the axis: π·20000²·30000 −
/// 2π·19000·(3000·4000/2). The cavity is the inner cylinder of radius 18000 up to 28000, less
/// the inner chamfer's ring: the chamfer's plane moved 2000 inwards meets the inner wall at
/// height 25333⅓ and the inner top at radius 16000, a triangle with legs 2000 and 2666⅔ whose
/// centroid is 18000 − 2000/3 from the axis: π·18000²·28000 − 2π·(52000/3)·(2000·(8000/3)/2).
/// The walls are the difference, π(2.7e12 + 832e9/9).
#[test]
fn a_chamfered_twenty_metre_cylinder_shells_with_two_metre_walls() {
    use std::f64::consts::PI;
    let body = cylinder(Vec3::ZERO, Vec3::Z, 20000.0, 30000.0).unwrap();
    let chamfered =
        chamfer_sides_carrying_face(&body, &[Vec3::new(12000.0, 16000.0, 30000.0)], 3000.0, ChamferSide::Distance(4000.0), false).unwrap();
    let walls = shell(&chamfered, &[Vec3::ZERO], 2000.0).unwrap();
    let volume = PI * (2.7e12 + 832.0e9 / 9.0);
    let m = measure(&walls).unwrap();
    assert!(((m.volume - volume) / volume).abs() < 1e-9, "volume {} against {volume}", m.volume);
}
