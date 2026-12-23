//! solidcore#3781: what two cylinders of radius 5 share where they cross at right angles and
//! overlap by a hair, a flat cushion between one patch of each wall. The rim ran up to 2.8e-5
//! inside the curve the walls cross in, and the cushion's area came out 8e-5 of itself small.
//!
//! The axes are `d` apart. At the height z over the first axis the section of the cushion is a
//! rectangle, 2 a wide across the first cylinder and 2 b across the second, a^2 = 25 - z^2 and
//! b^2 = 25 - (d - z)^2, so the volume is the integral of 4 a b over z from d - 5 to 5. The
//! first wall's two halves are 5 / a long per height and 2 b wide, so its patch is the integral
//! of 20 b / a, and the second's is as large. With z = d / 2 + h cos t, h = 5 - d / 2, both are
//! smooth and periodic in t, and the midpoint sum below holds them to rounding.
#![allow(clippy::unwrap_used, clippy::disallowed_methods)] // test: the reference uses roots

mod common;

use common::{all_fixes, rel};
use solidcore::math::{det, PI};
use solidcore_ops::boolean::boolean;
use solidcore_ops::{make_cylinder, Body, BooleanOp};

const R: f64 = 5.0;
const LENGTH: f64 = 30.0;

/// The cushion's volume and area, for axes `d` apart.
fn cushion(d: f64) -> (f64, f64) {
    let n = 400;
    let h = R - d / 2.0;
    let (mut volume, mut area) = (0.0, 0.0);
    for i in 0..n {
        let (sin, cos) = det::sin_cos(PI * (f64::from(i) + 0.5) / f64::from(n));
        let z = d / 2.0 + h * cos;
        let (a, b) = ((R * R - z * z).sqrt(), (R * R - (d - z) * (d - z)).sqrt());
        let dz = h * sin * PI / f64::from(n);
        volume += 4.0 * a * b * dz;
        area += 8.0 * R * b / a * dz;
    }
    (volume, area)
}

/// The cylinders along x and, `d` above, along y, each turned by `turn` about its own axis,
/// which turns its seam away from the other one.
fn cylinders(d: f64, turn: f64) -> (Body, Body) {
    let (s, c) = det::sin_cos(turn);
    let placed = |rows: [[f64; 4]; 4]| {
        let b = make_cylinder([0.0; 3], R, LENGTH).unwrap();
        b.transform(&rows).unwrap();
        b
    };
    let along_x = placed([
        [0.0, c, s, 0.0],
        [0.0, -s, c, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [-LENGTH / 2.0, 0.0, 0.0, 1.0],
    ]);
    let along_y = placed([
        [c, 0.0, s, 0.0],
        [s, 0.0, -c, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, -LENGTH / 2.0, d, 1.0],
    ]);
    (along_x, along_y)
}

/// The cushion's volume and area are the integrals', wherever the seams lie. At an overlap of
/// 0.01 the traced rim left the walls' crossing by more than the tolerance, and its spans now
/// have their arcs' lengths: a millionth, 8e-5 before. At the others it is within it as traced.
#[test]
fn the_cushion_two_grazing_cylinders_share_is_whole() {
    all_fixes();
    for (overlap, within) in [(0.01, 1e-6), (0.1, 5e-6), (0.3, 5e-6)] {
        for turn in [0.0, 0.6131, 2.0] {
            let d = 2.0 * R - overlap;
            let (one, two) = cylinders(d, turn);
            let b = boolean(one, two, BooleanOp::Intersect).unwrap().unwrap();
            let (volume, area) = cushion(d);
            let (dv, da) = (
                rel(b.volume(1e-8).unwrap(), volume),
                rel(b.area(1e-8).unwrap(), area),
            );
            assert!(
                dv < 1e-8 && da < within,
                "overlap {overlap}, turned {turn}: volume {dv:e}, area {da:e} off"
            );
        }
    }
}

/// The two joined, and one cut by the other: the same rim, seen from outside.
#[test]
fn grazing_cylinders_join_and_cut_to_the_whole_volume() {
    all_fixes();
    let d = 9.99;
    let (volume, area) = cushion(d);
    let whole = PI * R * R * LENGTH;
    let skin = 2.0 * PI * R * (LENGTH + R);
    for (op, v, a) in [
        (BooleanOp::Union, 2.0 * whole - volume, 2.0 * skin - area),
        (BooleanOp::Subtract, whole - volume, skin),
    ] {
        let (one, two) = cylinders(d, 0.6131);
        let b = boolean(one, two, op).unwrap().unwrap();
        let (dv, da) = (b.volume(1e-8).unwrap() - v, b.area(1e-8).unwrap() - a);
        // the area is held to 1.6e-6 of the cushion's, not of the cylinders'
        assert!(
            dv.abs() < 1e-7 && da.abs() < 1e-6,
            "{op:?}: volume {dv:e}, area {da:e} off"
        );
    }
}
